use rena_rdf::term::{NamedNode, Quad, Term};
use rena_storage::{
    discover_branches_in_dataset, is_valid_backup_filename, is_valid_dataset_name, Dataset,
    DatasetRegistry, DatasetRegistryError, DiskDataset, MemoryDataset, WriteTx,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[test]
fn dataset_and_backup_name_validators() {
    for good in ["default", "guandu", "proj_1-a", "A0"] {
        assert!(is_valid_dataset_name(good), "{good} should be valid");
    }
    let too_long = "a".repeat(65);
    for bad in [
        "", "$", "admin", ".", "..", "-lead", "_lead", "a/b", "a\\b", "a b", &too_long,
    ] {
        assert!(!is_valid_dataset_name(bad), "{bad:?} should be rejected");
    }

    assert!(is_valid_backup_filename("snap-001.rnbk"));
    for bad in ["", ".", "..", "...", "a/b.rnbk", "a\\b.rnbk", "../x.rnbk"] {
        assert!(!is_valid_backup_filename(bad), "{bad:?} should be rejected");
    }
}

#[test]
fn registry_crud_quota_retirement_and_hooks() {
    let mut initial = HashMap::new();
    initial.insert("default".to_string(), Arc::new(MemoryDataset::new(1)));
    let registry = DatasetRegistry::new(initial, "default", Some("rena-mem".into()));
    registry.set_max_datasets(Some(2));
    registry.set_factory(Some(Arc::new(|db_type, _name| {
        if db_type == "rena-mem" {
            Ok(Arc::new(MemoryDataset::new(1)))
        } else {
            Err(format!("expected rena-mem, got {db_type}"))
        }
    })));

    let cleaned = Arc::new(AtomicUsize::new(0));
    let guarded = Arc::new(AtomicBool::new(false));
    let cleaned_c = Arc::clone(&cleaned);
    let guarded_c = Arc::clone(&guarded);
    registry.register_cleanup_hook(Arc::new(move |_| {
        cleaned_c.fetch_add(1, Ordering::SeqCst);
    }));
    registry.register_delete_guard_hook(Arc::new(move |_| {
        guarded_c.store(true, Ordering::SeqCst);
        Ok(Box::new(()))
    }));

    assert!(registry.exists("default"));
    assert!(!registry.exists("missing"));

    let info = registry
        .create("guandu", Some("rena-mem"), Some(true))
        .expect("create within quota");
    assert_eq!(info.name, "guandu");
    assert!(info.union_default_graph);
    assert!(registry.exists("guandu"));
    assert_eq!(registry.list().len(), 2);

    assert!(matches!(
        registry.create("q3", Some("rena-mem"), None),
        Err(DatasetRegistryError::QuotaExceeded { max: 2, current: 2 })
    ));

    let held_arc = registry.get("guandu").unwrap();
    registry.delete("guandu").unwrap();
    assert!(guarded.load(Ordering::SeqCst));
    assert!(cleaned.load(Ordering::SeqCst) >= 2);
    assert!(!registry.exists("guandu"));

    // Still held by caller -> recreate returns Retiring conflict.
    assert!(matches!(
        registry.create("guandu", Some("rena-mem"), None),
        Err(DatasetRegistryError::Retiring(_))
    ));
    drop(held_arc);
    assert!(registry.create("guandu", Some("rena-mem"), None).is_ok());
}

#[test]
fn discover_branches_scans_meta_named_graphs() {
    let ds = MemoryDataset::new(1);
    let mut tx = ds.begin_write().unwrap();
    for branch in ["main", "whatif"] {
        tx.insert(&Quad {
            s: Term::NamedNode(NamedNode::new(format!(
                "urn:rena:world:guandu:branch:{branch}"
            ))),
            p: NamedNode::new("urn:rena:world:headDigest"),
            o: Term::Literal(rena_rdf::term::Literal {
                lexical: "h1".into(),
                datatype: None,
                lang: None,
                dir: None,
            }),
            g: Some(NamedNode::new(format!(
                "urn:rena:world:guandu:branch:{branch}:meta"
            ))),
        })
        .unwrap();
    }
    tx.insert(&Quad {
        s: Term::NamedNode(NamedNode::new("urn:other:s")),
        p: NamedNode::new("urn:other:p"),
        o: Term::NamedNode(NamedNode::new("urn:other:o")),
        g: Some(NamedNode::new("urn:rena:world:guandu:branch:ignored:state")),
    })
    .unwrap();
    tx.commit().unwrap();

    assert_eq!(
        discover_branches_in_dataset(&ds, "guandu"),
        vec!["main".to_string(), "whatif".to_string()]
    );
}

#[test]
fn registry_disk_compact_and_backup_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let backup_dir = tempfile::tempdir().unwrap();
    let ds = Arc::new(DiskDataset::open(dir.path(), 1).unwrap());
    {
        let mut tx = ds.begin_write().unwrap();
        tx.insert(&Quad::triple(
            Term::NamedNode(NamedNode::new("urn:s:1")),
            NamedNode::new("urn:p:1"),
            Term::NamedNode(NamedNode::new("urn:o:1")),
        ))
        .unwrap();
        tx.commit().unwrap();
    }
    let mut initial = HashMap::new();
    initial.insert("disk1".to_string(), ds);
    let reg = DatasetRegistry::new(initial, "disk1", Some("rena-disk".into()));
    assert!(matches!(
        reg.backup("disk1", Some("snap.rnbk")),
        Err(DatasetRegistryError::BackupNotConfigured(_))
    ));
    reg.set_backup_dir(Some(backup_dir.path().to_path_buf()));
    let c = reg.compact("disk1").unwrap();
    assert_eq!(c.dataset, "disk1");
    let b = reg.backup("disk1", Some("snap.rnbk")).unwrap();
    assert_eq!(b.max_txid, 1);
    assert!(backup_dir.path().join("snap.rnbk").exists());
}
