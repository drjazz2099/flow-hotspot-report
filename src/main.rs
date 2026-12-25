use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Default)]
struct FileStats {
    commits: usize,
    authors: BTreeSet<String>,
    lines_added: usize,
    lines_deleted: usize,
}

#[derive(Debug, Clone)]
struct HotspotRow {
    path: String,
    commits: usize,
    authors: usize,
    lines_changed: usize,
    score: f64,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct AssumptionsSummary {
    files: usize,
    open_questions: usize,
    answered_questions: usize,
}

#[derive(Debug)]
struct Report {
    repo_name: String,
    since_days: usize,
    total_commits: usize,
    total_authors: usize,
    p50_hours: f64,
    p85_hours: f64,
    p95_hours: f64,
    assumptions: AssumptionsSummary,
    hotspots: Vec<HotspotRow>,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn hotspot_score(commits: usize, authors: usize, lines_changed: usize) -> f64 {
    let weight = ((lines_changed + 2) as f64).log2();
    (commits * authors.max(1)) as f64 * weight
}

fn parse_git_log(output: &str) -> (Vec<i64>, BTreeSet<String>, BTreeMap<String, FileStats>) {
    let mut timestamps: Vec<i64> = Vec::new();
    let mut all_authors: BTreeSet<String> = BTreeSet::new();
    let mut files: BTreeMap<String, FileStats> = BTreeMap::new();
    let mut current_author = String::new();
    let mut seen_in_commit: BTreeSet<String> = BTreeSet::new();

    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("COMMIT|") {
            let mut parts = rest.splitn(2, '|');
            if let Some(ts_str) = parts.next() {
                if let Ok(ts) = ts_str.trim().parse::<i64>() {
                    timestamps.push(ts);
                }
            }
            current_author = parts.next().unwrap_or("unknown").trim().to_string();
            all_authors.insert(current_author.clone());
            seen_in_commit.clear();
            continue;
        }

        if line.trim().is_empty() {
            continue;
        }

        let mut cols = line.splitn(3, '\t');
        let added_s = cols.next().unwrap_or("0");
        let deleted_s = cols.next().unwrap_or("0");
        let path = match cols.next() {
            Some(p) if !p.trim().is_empty() => p.trim().to_string(),
            _ => continue,
        };

        let added = added_s.parse::<usize>().unwrap_or(0);
        let deleted = deleted_s.parse::<usize>().unwrap_or(0);

        let entry = files.entry(path.clone()).or_default();
        entry.lines_added += added;
        entry.lines_deleted += deleted;
        entry.authors.insert(current_author.clone());
        if seen_in_commit.insert(path) {
            entry.commits += 1;
        }
    }

    (timestamps, all_authors, files)
}

fn scan_assumptions(repo: &Path) -> AssumptionsSummary {
    let dir = repo.join("docs").join("assumptions");
    let mut summary = AssumptionsSummary::default();
    if !dir.is_dir() {
        return summary;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return summary;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&path) {
            summary.files += 1;
            for line in text.lines() {
                let t = line.trim_start();
                if t.starts_with("- [ ]") || t.starts_with("* [ ]") {
                    summary.open_questions += 1;
                } else if t.starts_with("- [x]")
                    || t.starts_with("- [X]")
                    || t.starts_with("* [x]")
                    || t.starts_with("* [X]")
                {
                    summary.answered_questions += 1;
                }
            }
        }
    }
    summary
}

fn build_report(repo: &Path, since_days: usize, top: usize) -> Result<Report, String> {
    let since_arg = format!("--since={} days ago", since_days);
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "log",
            &since_arg,
            "--no-merges",
            "--numstat",
            "--format=COMMIT|%ct|%an",
        ])
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;

    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let (mut timestamps, all_authors, files) = parse_git_log(&stdout);
    timestamps.sort_unstable();

    let mut deltas_hours: Vec<f64> = Vec::new();
    for pair in timestamps.windows(2) {
        let diff = (pair[1] - pair[0]).max(0) as f64 / 3600.0;
        deltas_hours.push(diff);
    }
    deltas_hours.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let mut hotspots: Vec<HotspotRow> = files
        .into_iter()
        .map(|(path, s)| {
            let lines_changed = s.lines_added + s.lines_deleted;
            let score = hotspot_score(s.commits, s.authors.len(), lines_changed);
            HotspotRow {
                path,
                commits: s.commits,
                authors: s.authors.len(),
                lines_changed,
                score,
            }
        })
        .collect();

    hotspots.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.path.cmp(&b.path))
    });
    hotspots.truncate(top);

    let repo_name = repo
        .canonicalize()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| repo.display().to_string());

    Ok(Report {
        repo_name,
        since_days,
        total_commits: timestamps.len(),
        total_authors: all_authors.len(),
        p50_hours: percentile(&deltas_hours, 0.50),
        p85_hours: percentile(&deltas_hours, 0.85),
        p95_hours: percentile(&deltas_hours, 0.95),
        assumptions: scan_assumptions(repo),
        hotspots,
    })
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn escape_json(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn render_json(r: &Report) -> String {
    let mut rows = String::new();
    for (i, h) in r.hotspots.iter().enumerate() {
        if i > 0 {
            rows.push(',');
        }
        rows.push_str(&format!(
            "\n    {{\"path\":\"{}\",\"commits\":{},\"authors\":{},\"linesChanged\":{},\"score\":{:.2}}}",
            escape_json(&h.path),
            h.commits,
            h.authors,
            h.lines_changed,
            h.score
        ));
    }
    format!(
        "{{\n  \"repo\":\"{}\",\n  \"sinceDays\":{},\n  \"totalCommits\":{},\n  \"totalAuthors\":{},\n  \"cadenceHours\":{{\"p50\":{:.2},\"p85\":{:.2},\"p95\":{:.2}}},\n  \"assumptions\":{{\"files\":{},\"open\":{},\"answered\":{}}},\n  \"hotspots\":[{}\n  ]\n}}\n",
        escape_json(&r.repo_name),
        r.since_days,
        r.total_commits,
        r.total_authors,
        r.p50_hours,
        r.p85_hours,
        r.p95_hours,
        r.assumptions.files,
        r.assumptions.open_questions,
        r.assumptions.answered_questions,
        rows
    )
}

fn render_html(r: &Report) -> String {
    let max_score = r.hotspots.first().map(|h| h.score).unwrap_or(1.0).max(1.0);

    let mut rows_html = String::new();
    if r.hotspots.is_empty() {
        rows_html.push_str(
            "<tr><td colspan=\"5\" class=\"muted\">No commits found in the selected window.</td></tr>",
        );
    } else {
        for h in &r.hotspots {
            let pct = ((h.score / max_score) * 100.0).round().clamp(4.0, 100.0);
            let bar_class = if pct >= 66.0 { "hot" } else { "warm" };
            rows_html.push_str(&format!(
                "<tr>\
                   <td class=\"mono path\">{}</td>\
                   <td class=\"num\">{}</td>\
                   <td class=\"num\">{}</td>\
                   <td class=\"num\">{}</td>\
                   <td class=\"bar-cell\"><div class=\"bar-track\"><div class=\"bar {}\" style=\"width:{:.0}%\"></div></div><span class=\"mono score\">{:.0}</span></td>\
                 </tr>\n",
                escape_html(&h.path),
                h.commits,
                h.authors,
                h.lines_changed,
                bar_class,
                pct,
                h.score
            ));
        }
    }

    let wait_note = if r.assumptions.files == 0 {
        "No <code>docs/assumptions/*.md</code> files found (optional).".to_string()
    } else {
        format!(
            "{} open · {} answered across {} file(s).",
            r.assumptions.open_questions, r.assumptions.answered_questions, r.assumptions.files
        )
    };

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Flow &amp; Hotspot Report · {repo}</title>
<style>
  :root {{ --sand:#FAF8F5; --paper:#F4F1EA; --ink:#1A1C1E; --muted:#5c6065; --terra:#B85D3B; --sage:#4A6B5D; }}
  * {{ box-sizing:border-box; }}
  body {{ margin:0; background:var(--sand); color:var(--ink); font-family:Inter, ui-sans-serif, system-ui, sans-serif; line-height:1.6; }}
  main {{ max-width:960px; margin:48px auto; padding:0 24px 64px; }}
  .eyebrow {{ font-family:ui-monospace, monospace; font-size:11px; letter-spacing:0.14em; text-transform:uppercase; color:var(--terra); font-weight:700; }}
  h1 {{ font-family:Georgia, serif; font-size:2rem; font-weight:600; margin:6px 0 4px; }}
  .sub {{ color:var(--muted); font-size:14px; margin:0 0 28px; }}
  .cards {{ display:grid; grid-template-columns:repeat(auto-fit, minmax(170px, 1fr)); gap:14px; margin-bottom:32px; }}
  .card {{ background:var(--paper); border:1px solid rgba(26,28,30,0.1); border-radius:10px; padding:16px 18px; }}
  .card .k {{ font-family:ui-monospace, monospace; font-size:10px; text-transform:uppercase; letter-spacing:0.1em; color:var(--muted); }}
  .card .v {{ font-family:Georgia, serif; font-size:1.65rem; margin-top:4px; color:var(--ink); }}
  .card.warn .v {{ color:var(--terra); }}
  .card.good .v {{ color:var(--sage); }}
  section {{ background:#fff; border:1px solid rgba(26,28,30,0.1); border-radius:12px; padding:22px; overflow-x:auto; }}
  h2 {{ font-family:Georgia, serif; font-size:1.25rem; margin:0 0 6px; }}
  table {{ width:100%; border-collapse:collapse; margin-top:14px; font-size:13.5px; }}
  th {{ text-align:left; font-family:ui-monospace, monospace; font-size:10px; text-transform:uppercase; letter-spacing:0.08em; color:var(--muted); border-bottom:1px solid rgba(26,28,30,0.12); padding:8px 10px; }}
  td {{ border-bottom:1px solid rgba(26,28,30,0.06); padding:10px; vertical-align:middle; }}
  .num {{ text-align:right; font-variant-numeric:tabular-nums; font-family:ui-monospace, monospace; }}
  .mono {{ font-family:ui-monospace, monospace; font-size:12px; }}
  .path {{ max-width:360px; word-break:break-all; }}
  .bar-cell {{ display:flex; align-items:center; gap:10px; min-width:170px; }}
  .bar-track {{ flex:1; height:8px; background:var(--paper); border-radius:99px; overflow:hidden; }}
  .bar {{ height:100%; border-radius:99px; }}
  .bar.hot {{ background:var(--terra); }}
  .bar.warm {{ background:var(--sage); }}
  .score {{ width:42px; text-align:right; color:var(--muted); }}
  .muted {{ color:var(--muted); font-size:13px; }}
  footer {{ margin-top:24px; font-family:ui-monospace, monospace; font-size:11px; color:var(--muted); }}
</style>
</head>
<body>
<main>
  <div class="eyebrow">AI Software Factory · Flow &amp; Hotspot Report</div>
  <h1>{repo}</h1>
  <p class="sub">Last {days} days · non-merge commits · generated with zero external dependencies.</p>

  <div class="cards">
    <div class="card"><div class="k">Commits</div><div class="v">{commits}</div></div>
    <div class="card"><div class="k">Contributors</div><div class="v">{authors}</div></div>
    <div class="card good"><div class="k">Cadence p50 / p85</div><div class="v">{p50:.1}h / {p85:.1}h</div></div>
    <div class="card warn"><div class="k">Open Wait: Input</div><div class="v">{open_q}</div></div>
  </div>

  <section>
    <h2>Code Hotspots (Change Frequency × Coupling Signal)</h2>
    <p class="muted">Score = commits × distinct authors × log₂(lines changed + 2). Focus refactoring where churn and friction overlap. {wait_note}</p>
    <table>
      <thead>
        <tr><th>Path</th><th class="num">Commits</th><th class="num">Authors</th><th class="num">Lines Δ</th><th>Hotspot Score</th></tr>
      </thead>
      <tbody>
        {rows}
      </tbody>
    </table>
  </section>

  <footer>Cadence p95: {p95:.1}h · Built for calm Kanban engineering flow · jazzkang.ch</footer>
</main>
</body>
</html>
"#,
        repo = escape_html(&r.repo_name),
        days = r.since_days,
        commits = r.total_commits,
        authors = r.total_authors,
        p50 = r.p50_hours,
        p85 = r.p85_hours,
        p95 = r.p95_hours,
        open_q = r.assumptions.open_questions,
        wait_note = wait_note,
        rows = rows_html
    )
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut repo = PathBuf::from(".");
    let mut out = PathBuf::from("flow-report.html");
    let mut since_days: usize = 90;
    let mut top: usize = 15;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--repo" if i + 1 < args.len() => {
                repo = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--since-days" if i + 1 < args.len() => {
                since_days = args[i + 1].parse().unwrap_or(90);
                i += 2;
            }
            "--top" if i + 1 < args.len() => {
                top = args[i + 1].parse().unwrap_or(15);
                i += 2;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: flow-hotspot-report [--repo PATH] [--out FILE] [--since-days N] [--top N] [--json]"
                );
                return;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let report = match build_report(&repo, since_days, top) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Error: {err}");
            std::process::exit(1);
        }
    };

    if as_json {
        print!("{}", render_json(&report));
    } else {
        let html = render_html(&report);
        if let Err(err) = fs::write(&out, html) {
            eprintln!("Failed to write {}: {err}", out.display());
            std::process::exit(1);
        }
        println!(
            "Wrote {} ({} commits, {} hotspots, {} open assumption(s)).",
            out.display(),
            report.total_commits,
            report.hotspots.len(),
            report.assumptions.open_questions
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commits_and_scores_hotspots() {
        let sample = "\
COMMIT|1700000000|Alice
10\t2\tsrc/billing.rs
4\t0\tsrc/api.rs
COMMIT|1700003600|Bob
5\t5\tsrc/billing.rs
";
        let (ts, authors, files) = parse_git_log(sample);
        assert_eq!(ts, vec![1700000000, 1700003600]);
        assert_eq!(authors.len(), 2);
        let billing = &files["src/billing.rs"];
        assert_eq!(billing.commits, 2);
        assert_eq!(billing.authors.len(), 2);
        assert_eq!(billing.lines_added + billing.lines_deleted, 22);
        assert!(
            hotspot_score(2, 2, 22) > hotspot_score(1, 1, 4),
            "multi-author churn should outrank single-touch file"
        );
    }

    #[test]
    fn computes_percentiles_accurately() {
        let values = vec![1.0, 2.0, 3.0, 10.0, 20.0];
        assert_eq!(percentile(&values, 0.50), 3.0);
        assert_eq!(percentile(&values, 0.95), 20.0);
        assert_eq!(percentile(&[], 0.85), 0.0);
    }

    #[test]
    fn escapes_html_and_counts_assumptions() {
        assert_eq!(
            escape_html("<script>&\"'"),
            "&lt;script&gt;&amp;&quot;&#39;"
        );
        let dir = env::temp_dir().join("flow_hotspot_test_assumptions");
        let _ = fs::remove_dir_all(&dir);
        let sub = dir.join("docs").join("assumptions");
        fs::create_dir_all(&sub).unwrap();
        fs::write(
            sub.join("prop-1.md"),
            "# Open\n- [ ] Tax rounding?\n- [x] Currency CHF\n* [ ] Retry limit?\n",
        )
        .unwrap();
        let summary = scan_assumptions(&dir);
        assert_eq!(
            summary,
            AssumptionsSummary {
                files: 1,
                open_questions: 2,
                answered_questions: 1
            }
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
