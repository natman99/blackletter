//! One-shot probe (untracked): load the full user pack and verify every
//! row parses, every feature reference resolves, and levels_for works.
use blackletter_types::database::corpus::Corpus;
use std::path::PathBuf;

fn main() {
    let mut c = Corpus::load_vendored().expect("vendored corpus");
    let dir = PathBuf::from(std::env::var("HOME").unwrap()).join(".config/blackletter/corpus");
    c.merge_dir(&dir).expect("user pack merges");
    let srd_sub_count = 12; // SRD subclasses
    let pack_subs: Vec<_> = c
        .subclasses
        .iter()
        .skip(srd_sub_count)
        .filter(|s| s.url.starts_with("tce:") || s.url.contains("clockwork"))
        .collect();
    println!("pack subclasses: {}", pack_subs.len());
    let mut bad = 0;
    for s in &pack_subs {
        let rows = c.levels_for(&s.class.index, Some(&s.index));
        if rows.is_empty() {
            println!("MISSING level rows: {} ({})", s.name, s.index);
            bad += 1;
            continue;
        }
        let mut feats = 0;
        for r in &rows {
            for f in &r.features {
                if c.feature(&f.index).is_none() {
                    println!(
                        "UNRESOLVED feature ref: {} @ {} L{}",
                        f.index, s.index, r.level
                    );
                    bad += 1;
                }
                feats += 1;
            }
        }
        println!(
            "  {:25} {:10} levels={:0>2} feats={}",
            s.name,
            s.class.index,
            rows.iter().map(|r| r.level).collect::<Vec<_>>().len(),
            feats
        );
    }
    if bad > 0 {
        println!("PROBLEMS: {bad}");
        std::process::exit(1);
    }
    println!("ALL OK");
}
