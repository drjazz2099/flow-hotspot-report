# flow-hotspot-report

A **zero-dependency Rust CLI** (standard library only) that turns any git repository, plus optional `docs/assumptions/*.md` files (such as those written by [`chaordic-io/discipline`](https://github.com/chaordic-io/discipline)), into a self-contained static HTML **Kanban & Hotspot Report**.

Built as a practical companion to **[Kanban for Your AI Software Factory: Engineering Flow](https://jazzkang.ch/insights/kanban-dashboard-for-ai-software-factory)** and **[Good Organisations Know How to Rust](https://jazzkang.ch/insights/good-organisations-know-how-to-rust)**.

## What It Measures

- **Hotspot score per file:** `commits × distinct_authors × log2(lines_changed + 2)` — surfacing high-churn, high-friction modules instead of ugly code nobody touches.
- **Commit cadence percentiles (`p50` / `p85` / `p95`):** inter-commit intervals in hours, because averages hide painful wait-time outliers.
- **Open `Wait: Input` questions:** counts unchecked (`- [ ]`) vs. answered (`- [x]`) questions under `docs/assumptions/*.md`.
- **Single-file HTML output:** zero JavaScript, zero external fonts or network calls, warm Swiss-editorial styling.

## Usage

```bash
# Run on the current repository (writes ./flow-report.html)
cargo run --release -- --repo . --out flow-report.html

# Limit history window or output JSON
cargo run --release -- --repo /path/to/repo --since-days 90 --json

# Run unit tests
cargo test
```

## Context

Read the full AI Software Factory trilogy at [jazzkang.ch](https://jazzkang.ch):

1. [Building an AI Software Factory: From Ticket to Production](https://jazzkang.ch/insights/building-an-ai-software-factory)
2. [Kanban for Your AI Software Factory: Engineering Flow](https://jazzkang.ch/insights/kanban-dashboard-for-ai-software-factory)
3. [AI Software Factories & Legacy: Where Engineering Goes Next](https://jazzkang.ch/insights/when-throughput-hits-legacy)

## License

MIT © 2026 Jazz Kang
