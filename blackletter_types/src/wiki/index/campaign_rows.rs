//! Campaign-layer row tests (campaign feature).
#[cfg(all(test, feature = "campaign"))]
use super::*;
use crate::campaign::{CampaignIndex, fixture};
use crate::wiki::{SourceLayer, WikiFilter, apply, lens::Lens};
use std::path::Path;

fn corpus_fixture() -> (Corpus, Library) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
    (
        Corpus::load(&dir, crate::database::reference::Edition::Y2014).expect("vendored corpus"),
        Library::default(),
    )
}

fn campaign_fixture(tag: &str) -> (Corpus, Library, CampaignIndex, std::path::PathBuf) {
    let (c, l) = corpus_fixture();
    let dir = std::env::temp_dir().join(format!("bl_wiki_campaign_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    fixture::create_fixture_vault(&dir).expect("fixture vault");
    (c, l, CampaignIndex::load(&dir), dir)
}

#[test]
fn campaign_notes_join_as_one_row_per_claimed_kind() {
    let (c, l, ci, dir) = campaign_fixture("rows");
    let ix = WikiIndex::build(&c, &l, Some(&ci));
    let wash = ix
        .find(WikiKind::Character, "Endara/Wash.md")
        .expect("Wash character row");
    assert_eq!(ix.row(wash).id.layer, SourceLayer::Campaign);
    assert_eq!(ix.row(wash).entry.name(), "Wash");
    // Campaign rows carry no SRD facets — an empty bag, never a panic.
    assert_eq!(ix.row(wash).facets, FacetBag::default());
    // A note claiming two kinds yields two rows, same path.
    assert!(
        ix.find(WikiKind::Event, "Endara/Events/The Conjuring.md")
            .is_some()
    );
    assert!(
        ix.find(WikiKind::Lore, "Endara/Events/The Conjuring.md")
            .is_some()
    );
    // `#quote` is not a kind: the session note gets no row at all.
    assert!(
        ix.find(WikiKind::Character, "Endara/Session 17.md")
            .is_none()
    );
    // `kind:character` answers with the campaign rows.
    let f = WikiFilter {
        kinds: vec![WikiKind::Character],
        ..Default::default()
    };
    let names: Vec<String> = apply(&ix, &f, None)
        .iter()
        .map(|&i| ix.row(i).entry.name().to_string())
        .collect();
    assert!(names.contains(&"Wash".to_string()));
    assert!(names.contains(&"Aldric Underwood".to_string()));
    // The SRD side is untouched by the merge.
    assert_eq!(ix.kind_counts()[&WikiKind::Spell], 319);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn campaign_wikilinks_backlink_the_named_srd_row() {
    let (c, l, ci, dir) = campaign_fixture("backlinks");
    let ix = WikiIndex::build(&c, &l, Some(&ci));
    let wash = ix
        .find(WikiKind::Character, "Endara/Wash.md")
        .expect("Wash row");
    let fb = ix
        .find(WikiKind::Spell, "fire-bolt")
        .expect("Fire Bolt row");
    assert_eq!(ix.row(fb).entry.name(), "Fire Bolt");
    assert!(
        ix.row(wash)
            .links_out
            .contains(&(WikiKind::Spell, "fire-bolt".to_string()))
    );
    // The SRD spell row's backlinks include the campaign row.
    assert!(
        ix.backlinks(&(WikiKind::Spell, "fire-bolt".to_string()))
            .contains(&(wash as u32))
    );
    // Links naming no SRD entry ("Wand of smiles", "Old Endara",
    // "Aldric") resolve to nothing — and nothing dangles anywhere.
    for r in ix.rows() {
        for t in &r.links_out {
            assert!(
                ix.find(t.0, &t.1).is_some(),
                "dangling link {t:?} from {}",
                r.entry.name()
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn campaign_haystack_covers_aliases_tags_and_body() {
    let (c, l, ci, dir) = campaign_fixture("hay");
    let ix = WikiIndex::build(&c, &l, Some(&ci));
    // Alias from frontmatter props.
    let f = WikiFilter {
        text: vec!["carden".into()],
        ..Default::default()
    };
    let hits = apply(&ix, &f, None);
    assert!(hits.iter().any(|&i| {
        let r = ix.row(i);
        r.entry.name() == "Aldric Underwood" && r.id.layer == SourceLayer::Campaign
    }));
    // Body text (first 400 chars, read at build).
    let f = WikiFilter {
        text: vec!["sorcerer".into()],
        ..Default::default()
    };
    let hits = apply(&ix, &f, None);
    assert!(hits.iter().any(|&i| {
        let r = ix.row(i);
        r.entry.name() == "Aldric Underwood" && r.id.layer == SourceLayer::Campaign
    }));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn campaign_rows_are_never_lens_matched() {
    let (c, l, ci, dir) = campaign_fixture("lens");
    let ix = WikiIndex::build(&c, &l, Some(&ci));
    let wash = ix.row(ix.find(WikiKind::Character, "Endara/Wash.md").unwrap());
    let sheet = crate::sheet::Character::default();
    assert!(
        !apply(
            &ix,
            &WikiFilter {
                kinds: vec![WikiKind::Character],
                lens: Some(Lens::Owned),
                ..Default::default()
            },
            Some(super::super::lens::SheetContext {
                c: &sheet,
                lens: super::super::lens::SheetLens::default(),
            }),
        )
        .iter()
        .any(|&i| ix.row(i).id.layer == SourceLayer::Campaign)
    );
    assert!(!super::super::lens::lens_matches(
        &wash.id,
        wash.entry.name(),
        &wash.facets,
        Lens::Eligible,
        &super::super::lens::SheetContext {
            c: &sheet,
            lens: super::super::lens::SheetLens::default(),
        },
    ));
    let _ = std::fs::remove_dir_all(&dir);
}
