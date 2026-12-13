use super::{Event::*, *};
fn load(content: Option<String>) -> Library {
    let mut l = Library::default();
    let mut ops = vec![];
    l.load(&mut ops);
    assert!(matches!(ops[..], [Operation::LoadRecipes]));
    l.update(
        Loaded {
            content,
            error: None,
        },
        &mut ops,
    );
    l
}
impl Library {
    fn send(&mut self, event: Event) {
        let mut ops = vec![];
        self.update(event, &mut ops);
        assert!(ops.is_empty());
    }
    fn commit(&mut self, event: Event) -> String {
        let mut ops = vec![];
        self.update(event, &mut ops);
        let [Operation::SaveRecipes { request, content }] = &ops[..] else {
            panic!()
        };
        self.send(Saved {
            request: *request,
            error: None,
        });
        content.clone()
    }
    fn change(&mut self, key: &str, value: &str) {
        self.send(Change {
            key: key.into(),
            value: value.into(),
        });
    }
}
fn import(doc: &Value) -> Event {
    Imported {
        filename: "DAWN.JSN".into(),
        content: doc.to_string(),
    }
}
#[test]
fn original_remix_round_trips_without_losing_credits_or_overrides() {
    let original = json!({"v":1,"name":"Dawn","author":"A","source_url":"https://example.org/dawn","source_attribution":"A","film_simulation":"Classic Chrome","overrides":{"exr2":{"highlight":1}}});
    let mut l = load(None);
    l.commit(import(&original));
    assert_eq!(l.view().detail.unwrap().remix.as_deref(), Some("Remix"));
    l.send(Edit);
    assert!(!l.editing());
    l.send(Remix);
    l.change("source_url", "invalid");
    l.change("author", "invalid");
    l.change("remixed_by", "B");
    l.change("highlight", "5");
    assert!(
        l.draft
            .as_ref()
            .unwrap()
            .document
            .get("highlight")
            .is_none()
    );
    l.change("highlight", "0.5");
    let mut restored = load(Some(l.commit(Save)));
    assert_eq!(restored.items[0].document, original);
    restored.send(Filter { id: "Mine".into() });
    assert_eq!(restored.view().rows.len(), 1);
    restored.send(Open { id: 2 });
    let detail = restored.view().detail.unwrap();
    assert_eq!(detail.edit.as_deref(), Some("Edit"));
    let export = detail.export.unwrap();
    let link = Document::parse(export.link.as_ref().unwrap()).unwrap();
    let copy: Value = serde_json::from_str(link.json()).unwrap();
    assert_eq!(
        copy,
        serde_json::from_str::<Value>(&export.content).unwrap()
    );
    for key in ["overrides", "source_attribution", "author", "source_url"] {
        assert_eq!(original[key], copy[key]);
    }
    assert_eq!(copy["based_on"], "DAWN.JSN");
    assert_eq!(copy["remixed_by"], "B");
    assert_eq!(copy["highlight"], 0.5);
}
#[test]
fn import_preserves_distinct_same_name_files_and_large_json() {
    let mut l = load(None);
    let large = json!({"name":"Dawn","film_simulation":"DAWN.JSN","extra":"x".repeat(2049)});
    let film = json!({"name":"Dawn","base":"classic-chrome"});
    l.commit(import(&film));
    assert!(l.view().detail.unwrap().export.unwrap().link.is_none());
    l.send(Close);
    l.commit(import(&large));
    let export = l.view().detail.unwrap().export.unwrap();
    assert!(export.link.is_none());
    assert_eq!(
        serde_json::from_str::<Value>(&export.content).unwrap(),
        large
    );
    l.send(Close);
    l.send(import(&large));
    assert_eq!(l.items.len(), 2);
    assert_ne!(l.items[0].filename, l.items[1].filename);
    l.send(Filter { id: "Film".into() });
    assert_eq!(l.view().rows.len(), 1);
}
#[test]
fn failed_save_keeps_draft_and_stale_acknowledgment_cannot_commit() {
    let mut l = load(None);
    l.send(New);
    l.send(Save);
    l.change("name", "Night");
    l.update(Save, &mut vec![]);
    l.send(Saved {
        request: 0,
        error: None,
    });
    assert!(l.items.is_empty());
    l.send(Saved {
        request: 1,
        error: Some("Disk full".into()),
    });
    assert!(l.items.is_empty());
    assert!(l.view().detail.unwrap().editing);
    l.commit(Save);
    l.send(Edit);
    l.change("name", "Day");
    l.send(Cancel);
    assert_eq!(l.items[0].title(), "Night");
    let mut bad = load(Some("truncated".into()));
    bad.send(New);
    assert!(!bad.view().ready);
    assert!(bad.view().detail.is_none());
}

#[test]
fn studio_collection_filters_and_remixes_keep_the_source_intact() {
    let mut library = Library::studio();
    let camera = [5, 6, 10];
    library.send(Close);
    let view = library.browser(&camera, Some(6));
    assert_eq!(view.rows.len(), 12);
    assert!(view.rows.iter().all(|row| row.photo.is_some()));
    assert!(
        view.rows
            .iter()
            .any(|row| row.current && row.title == "Late Summer")
    );
    library.send(Filter {
        id: "On Camera".into(),
    });
    let on_camera = library.browser(&camera, None);
    assert_eq!(on_camera.rows.len(), 3);
    assert!(on_camera.rows.iter().all(|row| row.on_camera));
    library.send(Open { id: 5 });
    let protected = library.view().detail.unwrap();
    assert!(protected.edit.is_none());
    assert_eq!(protected.remix.as_deref(), Some("Remix"));
    library.send(Remix);
    library.change("name", "Golden Hour");
    library.change("remixed_by", "Me");
    library.commit(Save);
    let remix = library.view().detail.unwrap();
    assert_eq!(remix.title, "Golden Hour");
    assert_eq!(remix.edit.as_deref(), Some("Edit"));
    assert!(remix.credit.contains("FujiMod"));
    assert!(remix.credit.contains("Remixed by Me"));
    library.send(Close);
    library.send(Filter { id: "Mine".into() });
    let mine = library.view();
    assert!(!mine.rows.iter().any(|row| row.id == 5));
    assert!(mine.rows.iter().any(|row| row.title == "Golden Hour"));
    library.send(Open { id: 5 });
    assert_eq!(
        library.view().detail.unwrap().export.unwrap().content,
        protected.export.unwrap().content
    );
}

#[test]
fn writable_settings_and_remixes_can_branch_without_overwriting_the_parent() {
    let mut library = load(None);
    let original =
        json!({"name":"雪".repeat(21),"author":"A","film_simulation":"Provia","custom":42});
    library.commit(import(&original));
    for parent in 1..=2 {
        let detail = library.view().detail.unwrap();
        assert_eq!(detail.edit.as_deref(), Some("Edit"));
        assert_eq!(detail.remix.as_deref(), Some("Remix"));
        library.send(Remix);
        assert!(library.view().detail.unwrap().can_save);
        library.send(Cancel);
        assert_eq!(library.applicable(), Some(parent));
        library.send(Remix);
        let draft = &library.draft.as_ref().unwrap().document;
        assert!(draft.get("remixed_by").is_none());
        library.change("remixed_by", if parent == 1 { "B" } else { "C" });
        library = load(Some(library.commit(Save)));
        library.send(Open { id: parent + 1 });
    }
    let [first, second, third] = library.items.as_slice() else {
        panic!()
    };
    assert_eq!(first.document, original);
    assert_eq!(second.document["based_on"], first.filename);
    assert_eq!(second.document["remixed_by"], "B");
    assert_eq!(third.document["based_on"], second.filename);
    assert_eq!(third.document["author"], "A");
    assert_eq!(third.document["custom"], 42);
    assert_eq!(third.document["remixed_by"], "C");
    assert_ne!(third.filename, second.filename);
}
