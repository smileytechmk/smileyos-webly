//! web-render S6: CSS parse time over sheets saved on disk (`cargo run --release --example cssparse -- a.css b.css`).
fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let srcs: Vec<String> = files.iter().filter_map(|f| std::fs::read(f).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).collect();
    let bytes: usize = srcs.iter().map(|s| s.len()).sum();
    let rounds: usize = std::env::var("ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
    let mut best = u128::MAX;
    let mut rules = 0;
    for _ in 0..rounds {
        let t0 = std::time::Instant::now();
        rules = 0;
        for s in &srcs {
            rules += smiley_web::css::parse_stylesheet(s).rules.len();
        }
        best = best.min(t0.elapsed().as_micros());
    }
    println!("{} sheets, {} KB, {} rules: parse {} ms (best of {})", srcs.len(), bytes / 1024, rules, best / 1000, rounds);
}
