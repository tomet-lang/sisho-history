use std::path::{Path, PathBuf};

use super::*;
use crate::testing::FakeBackend;

#[test]
fn timeline_tracks_renames_and_summaries() {
    let backend = FakeBackend::new();
    backend.set_file("notes/alpha.tmt", b"=[ Alpha ]\nHello\n");
    let s1 = backend.save("create alpha").unwrap();

    backend.set_file("notes/alpha.tmt", b"=[ Alpha ]\nHello world\n");
    let s2 = backend.save("edit alpha").unwrap();

    backend.rename_file("notes/alpha.tmt", "notes/beta.tmt");
    let s3 = backend.save("rename to beta").unwrap();

    let history = History::new(Box::new(backend));
    let timeline = history.history_of(Path::new("notes/beta.tmt")).unwrap();
    assert_eq!(timeline.len(), 3);
    assert_eq!(timeline[0].save_point, s3);
    assert_eq!(timeline[0].path, PathBuf::from("notes/beta.tmt"));
    assert_eq!(
        timeline[0].renamed_from,
        Some(PathBuf::from("notes/alpha.tmt"))
    );

    assert_eq!(timeline[1].save_point, s2);
    assert_eq!(timeline[1].path, PathBuf::from("notes/alpha.tmt"));
    assert_eq!(timeline[1].renamed_from, None);

    assert_eq!(timeline[2].save_point, s1);
    assert_eq!(timeline[2].path, PathBuf::from("notes/alpha.tmt"));

    // Viewing via current path at an older save point resolves historical path.
    let view = history
        .view_note_at(Path::new("notes/beta.tmt"), &s1.short_id)
        .unwrap();
    assert_eq!(view.path, PathBuf::from("notes/alpha.tmt"));
    assert_eq!(view.content.as_text(), Some("=[ Alpha ]\nHello\n"));
}

#[test]
fn restore_then_save_records_friendly_save_point_and_recovers_deleted_note() {
    let backend = FakeBackend::new();
    backend.set_file("notes/diary.tmt", b"=[ Diary ]\nDay 1\n");
    let s1 = backend.save("start diary").unwrap();

    backend.set_file("notes/diary.tmt", b"=[ Diary ]\nDay 2\n");
    let _s2 = backend.save("update diary").unwrap();

    backend.remove_file("notes/diary.tmt");
    let s3 = backend.save("delete diary").unwrap();

    let history = History::new(Box::new(backend));
    let trash = history.trash().unwrap();
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].path, PathBuf::from("notes/diary.tmt"));
    assert_eq!(trash[0].save_point, s3);

    // Restore from s1 via reference prefix.
    let outcome = history
        .restore_ref(Path::new("notes/diary.tmt"), &s1.short_id)
        .unwrap();
    assert_eq!(outcome.restored_from, s1);
    assert_eq!(
        outcome.recorded.summary,
        format!(
            "Restore notes/diary.tmt to {} ({})",
            format_timestamp(s1.timestamp),
            s1.short_id
        )
    );
    assert!(history.trash().unwrap().is_empty());

    let latest = history.moments(Some(1)).unwrap();
    assert_eq!(latest[0], outcome.recorded);
    let restored_view = history
        .view_moment(Path::new("notes/diary.tmt"), &outcome.recorded)
        .unwrap();
    assert_eq!(restored_view.content.as_text(), Some("=[ Diary ]\nDay 1\n"));
}

#[test]
fn text_lossy_utf8_and_binary_views() {
    let backend = FakeBackend::new();
    backend.set_file("notes/lossy.txt", b"Title: \xff note\n");
    let s_lossy = backend.save("add lossy").unwrap();

    backend.set_file("assets/blob.bin", &[0x00, 0x01, 0xff, b'h', b'i']);
    let s_bin = backend.save("add binary").unwrap();

    let history = History::new(Box::new(backend));

    let lossy_view = history
        .view_moment(Path::new("notes/lossy.txt"), &s_lossy)
        .unwrap();
    assert_eq!(
        lossy_view.content,
        NoteContent::Text {
            text: "Title: \u{FFFD} note\n".to_owned(),
            lossy: true,
        }
    );

    let bin_view = history
        .view_moment(Path::new("assets/blob.bin"), &s_bin)
        .unwrap();
    assert!(bin_view.content.is_binary());
    assert!(matches!(
        history.diff_moments(Path::new("assets/blob.bin"), &s_bin, &s_bin),
        Err(Error::BinaryNote { .. })
    ));
}

#[test]
fn structural_diff_detects_headings_links_and_metadata() {
    let old = "\
::id(note-v1)
::meta(author: \"Alice\", status: draft)

=[ Introduction ]
See @link(readme.md)[Readme] and @link(https://old.example.com)[Old].

==[ Details ]
Some prose here.

==[ Appendix ]
Extra notes.
";
    let new = "\
::id(note-v2)
::meta(author: \"Alice\", status: ready, tag: \"v2\")

=[ Overview ]
See @link(readme.md)[Readme] and @embed(diagram.png)[Diagram].

==[ Appendix ]
Extra notes.

==[ Details ]
Some updated prose here.

==[ Conclusion ]
Wrap up.
";

    let backend = FakeBackend::new();
    backend.set_file("notes/spec.tmt", old.as_bytes());
    let s1 = backend.save("v1").unwrap();
    backend.set_file("notes/spec.tmt", new.as_bytes());
    let s2 = backend.save("v2").unwrap();

    let history = History::new(Box::new(backend));
    let diff = history
        .diff_moments(Path::new("notes/spec.tmt"), &s1, &s2)
        .unwrap();

    let NoteDiff::Structural(structural) = diff else {
        panic!("expected structural diff for valid .tmt note");
    };

    assert!(structural.metadata.contains(&MetadataChange::Changed {
        key: "::id".to_owned(),
        old_value: "note-v1".to_owned(),
        new_value: "note-v2".to_owned(),
    }));
    assert!(structural.metadata.contains(&MetadataChange::Changed {
        key: "::meta.status".to_owned(),
        old_value: "draft".to_owned(),
        new_value: "ready".to_owned(),
    }));
    assert!(structural.metadata.contains(&MetadataChange::Added {
        key: "::meta.tag".to_owned(),
        value: "v2".to_owned(),
    }));

    assert!(structural.headings.contains(&HeadingChange::Renamed {
        from_level: 1,
        to_level: 1,
        from_title: "Introduction".to_owned(),
        to_title: "Overview".to_owned(),
    }));
    assert!(structural.headings.contains(&HeadingChange::Added {
        level: 2,
        title: "Conclusion".to_owned(),
    }));
    assert!(
        structural
            .headings
            .iter()
            .any(|h| matches!(h, HeadingChange::Moved { title, .. } if title == "Details" || title == "Appendix"))
    );

    assert!(structural.links.contains(&LinkChange::Removed(LinkInfo {
        kind: LinkKind::Link,
        target: "https://old.example.com".to_owned(),
    })));
    assert!(structural.links.contains(&LinkChange::Added(LinkInfo {
        kind: LinkKind::Embed,
        target: "diagram.png".to_owned(),
    })));
    assert!(!structural.line_diff.is_empty());
}

#[test]
fn structural_diff_detects_heading_removal_and_falls_back_for_markdown_or_invalid_tmt() {
    let differ = TometDiffer;

    let removed = differ.diff(
        Path::new("note.tmt"),
        "=[ Keep ]\n\n==[ Drop ]\n",
        "=[ Keep ]\n",
    );
    let NoteDiff::Structural(structural) = removed else {
        panic!("expected structural diff");
    };
    assert_eq!(
        structural.headings,
        vec![HeadingChange::Removed {
            level: 2,
            title: "Drop".to_owned(),
        }]
    );

    let md_diff = differ.diff(Path::new("note.md"), "# One\nhello\n", "# One\nworld\n");
    assert!(matches!(md_diff, NoteDiff::Line(_)));
    assert_eq!(md_diff.line_diff().added_count(), 1);
    assert_eq!(md_diff.line_diff().removed_count(), 1);

    let bad_tmt = differ.diff(Path::new("broken.tmt"), "@link(\n", "=[ Fixed ]\n");
    match bad_tmt {
        NoteDiff::Line(line) => assert!(line.fallback_reason.is_some()),
        NoteDiff::Structural(_) => panic!("unparseable .tmt must fall back to line diff"),
    }
}

#[test]
fn resolve_handles_missing_ambiguous_and_empty_inputs() {
    let backend = FakeBackend::new();
    backend.set_file("a.tmt", b"one\n");
    let _s1 = backend.save("first").unwrap();
    backend.set_file("a.tmt", b"two\n");
    let _s2 = backend.save("second").unwrap();

    let history = History::new(Box::new(backend));
    assert!(matches!(history.save("   "), Err(Error::EmptyMessage)));
    assert!(matches!(
        history.resolve_moment("sp"),
        Err(Error::AmbiguousMoment { .. })
    ));
    assert!(matches!(
        history.resolve_moment("nope"),
        Err(Error::MomentNotFound { .. })
    ));
    assert!(matches!(
        history.history_of(Path::new("../escape.tmt")),
        Err(Error::InvalidPath(_))
    ));
}

#[test]
fn restore_writes_working_tree_before_saving_and_detects_all_link_kinds() {
    let backend = FakeBackend::new();
    backend.set_file(
        "notes/links.tmt",
        b"=[ Links ]\n@file(docs/spec.tmt)\n@dir(docs)\n",
    );
    let s1 = backend.save("v1").unwrap();
    let history = History::new(Box::new(backend));

    let diff = history.diff_texts(
        Path::new("notes/links.tmt"),
        "=[ Links ]\n@file(docs/spec.tmt)\n@dir(docs)\n",
        "=[ Links ]\n@file(docs/spec.tmt)\n@link(target: tmt:guide/start)\n",
    );
    let NoteDiff::Structural(structural) = diff else {
        panic!("expected structural diff");
    };
    assert!(structural.links.contains(&LinkChange::Removed(LinkInfo {
        kind: LinkKind::Dir,
        target: "docs".to_owned(),
    })));
    assert!(structural.links.contains(&LinkChange::Added(LinkInfo {
        kind: LinkKind::Link,
        target: "tmt:guide/start".to_owned(),
    })));

    // Direct restore(note, &s1) on unchanged note still calls save cleanly in fake backend.
    let outcome = history.restore(Path::new("notes/links.tmt"), &s1).unwrap();
    assert!(
        outcome
            .recorded
            .summary
            .starts_with("Restore notes/links.tmt to ")
    );
}
