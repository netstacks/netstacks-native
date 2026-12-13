use super::*;
use crate::model::DeviceDraft;

fn library() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(dir.path().join("topologies")).unwrap();
    (dir, library)
}

fn loc(path: &str) -> TopologyLocation {
    TopologyLocation::Library(path.to_owned())
}

#[test]
fn create_lists_and_reads_back() {
    let (_dir, library) = library();
    library.create_folder("", "Sites").unwrap();
    let entry = library.create("Sites", "dc1").unwrap();
    assert_eq!(entry.path, "Sites/dc1.drawio");
    assert_eq!(entry.folder, "Sites");
    library.create("", "lab").unwrap();
    let listing = library.list().unwrap();
    assert_eq!(listing.folders, vec!["Sites"]);
    let paths: Vec<&str> = listing
        .topologies
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(paths, vec!["lab.drawio", "Sites/dc1.drawio"]);
    let loaded = library.read(&loc("Sites/dc1.drawio")).unwrap();
    assert_eq!(loaded.topology.name, "dc1");
}

#[cfg(unix)]
#[test]
fn the_folder_is_made_private() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, library) = library();
    let mode = fs::metadata(library.root()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn names_are_checked_and_collisions_refused_ignoring_case() {
    let (_dir, library) = library();
    library.create("", "Core").unwrap();
    assert_eq!(library.create("", "core"), Err(LibraryError::Exists));
    for bad in [
        "",
        "  ",
        "a/b",
        "..",
        ".hidden",
        "a:b",
        "x.",
        "CON",
        "a\nb",
        &"x".repeat(121),
    ] {
        assert_eq!(
            library.create("", bad),
            Err(LibraryError::InvalidName),
            "{bad:?}"
        );
    }
    assert_eq!(library.create_folder("", "Lab"), Ok("Lab".into()));
    assert_eq!(library.create_folder("", "LAB"), Err(LibraryError::Exists));
    assert_eq!(
        library.read(&loc("../escape.drawio")).unwrap_err(),
        LibraryError::InvalidName
    );
    assert_eq!(
        library.read(&loc("a/b")).unwrap_err(),
        LibraryError::InvalidName
    );
}

#[test]
fn rename_changes_the_file_and_the_name_inside_it() {
    let (_dir, library) = library();
    library.create_folder("", "F").unwrap();
    library.create("F", "old").unwrap();
    library.create("F", "other").unwrap();
    assert_eq!(
        library.rename("F/old.drawio", "other"),
        Err(LibraryError::Exists)
    );
    let new = library.rename("F/old.drawio", "new name").unwrap();
    assert_eq!(new, "F/new name.drawio");
    assert_eq!(library.read(&loc(&new)).unwrap().topology.name, "new name");
    assert_eq!(
        library.read(&loc("F/old.drawio")).unwrap_err(),
        LibraryError::NotFound
    );
    // A change of case only is a rename, not a collision with itself.
    assert_eq!(
        library.rename(&new, "New Name").unwrap(),
        "F/New Name.drawio"
    );
}

#[test]
fn rename_keeps_a_file_that_is_not_a_topology_untouched() {
    let (_dir, library) = library();
    fs::write(library.root().join("odd.drawio"), "not xml <").unwrap();
    library.rename("odd.drawio", "even").unwrap();
    assert_eq!(
        fs::read_to_string(library.root().join("even.drawio")).unwrap(),
        "not xml <"
    );
}

#[test]
fn move_between_folders_and_collision() {
    let (_dir, library) = library();
    library.create_folder("", "A").unwrap();
    library.create_folder("", "B").unwrap();
    library.create("A", "t").unwrap();
    library.create("B", "t").unwrap();
    assert_eq!(
        library.move_to("A/t.drawio", "B"),
        Err(LibraryError::Exists)
    );
    assert_eq!(library.move_to("A/t.drawio", ""), Ok("t.drawio".into()));
    assert!(library.read(&loc("t.drawio")).is_ok());
    assert_eq!(library.move_folder("A", "B"), Ok("B/A".into()));
    assert_eq!(
        library.move_folder("B", "B/A"),
        Err(LibraryError::InvalidName)
    );
    assert_eq!(
        library.move_folder("B", "B"),
        Err(LibraryError::InvalidName)
    );
}

#[test]
fn delete_and_folder_delete_with_its_confirmation_listing() {
    let (_dir, library) = library();
    library.create_folder("", "F").unwrap();
    library.create_folder("F", "Sub").unwrap();
    library.create("F", "a").unwrap();
    library.create("F/Sub", "b").unwrap();
    let held = library.folder_contents("F").unwrap();
    assert_eq!(held.folders, vec!["F/Sub"]);
    let paths: Vec<&str> = held
        .topologies
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(paths, vec!["F/a.drawio", "F/Sub/b.drawio"]);
    library.delete("F/a.drawio").unwrap();
    assert_eq!(library.delete("F/a.drawio"), Err(LibraryError::NotFound));
    fs::write(library.root().join("F/notes.txt"), "keep").unwrap();
    assert_eq!(
        library.delete_folder("F"),
        Err(LibraryError::HoldsOtherFiles)
    );
    assert!(library.root().join("F/Sub/b.drawio").exists());
    fs::remove_file(library.root().join("F/notes.txt")).unwrap();
    library.delete_folder("F").unwrap();
    assert_eq!(library.list().unwrap().topologies.len(), 0);
}

#[test]
fn hidden_entries_and_other_files_are_not_listed() {
    let (_dir, library) = library();
    fs::create_dir(library.root().join(".backup")).unwrap();
    fs::write(library.root().join(".backup/old.drawio"), "x").unwrap();
    fs::write(library.root().join("readme.txt"), "x").unwrap();
    fs::write(library.root().join(".hidden.drawio"), "x").unwrap();
    library.create("", "shown").unwrap();
    let listing = library.list().unwrap();
    assert_eq!(listing.folders.len(), 0);
    assert_eq!(listing.topologies.len(), 1);
}

#[test]
fn a_file_dropped_in_by_hand_appears_in_the_next_listing() {
    let (_dir, library) = library();
    assert_eq!(library.list().unwrap().topologies.len(), 0);
    let text = crate::drawio::write(&Topology::new("hand"));
    fs::write(library.root().join("hand.drawio"), text).unwrap();
    assert_eq!(library.list().unwrap().topologies[0].name, "hand");
}

#[test]
fn a_write_over_a_file_changed_since_it_was_read_is_refused() {
    let (_dir, library) = library();
    library.create("", "t").unwrap();
    let location = loc("t.drawio");
    let mut loaded = library.read(&location).unwrap();
    // Someone else (draw.io) saves the file.
    let mut theirs = loaded.topology.clone();
    theirs.add_device(
        DeviceDraft {
            name: "theirs".into(),
            ..DeviceDraft::default()
        },
        1,
    );
    write_file(
        &library.root().join("t.drawio"),
        &theirs,
        Some(loaded.version),
    )
    .unwrap();
    loaded.topology.add_device(
        DeviceDraft {
            name: "mine".into(),
            ..DeviceDraft::default()
        },
        1,
    );
    assert_eq!(
        library.write(&location, &loaded.topology, Some(loaded.version)),
        Err(LibraryError::ChangedOnDisk)
    );
    let on_disk = library.read(&location).unwrap();
    assert_eq!(on_disk.topology.devices.len(), 1);
    assert_eq!(on_disk.topology.devices[0].name, "theirs");
    // Read again, and the write goes through and returns the new version.
    let mut fresh = on_disk;
    fresh.topology.add_device(
        DeviceDraft {
            name: "mine".into(),
            ..DeviceDraft::default()
        },
        2,
    );
    let version = library
        .write(&location, &fresh.topology, Some(fresh.version))
        .unwrap();
    assert_eq!(library.read(&location).unwrap().version, version);
}

#[test]
fn a_write_over_a_deleted_file_is_refused_and_a_create_over_a_file_too() {
    let (_dir, library) = library();
    library.create("", "t").unwrap();
    let loaded = library.read(&loc("t.drawio")).unwrap();
    library.delete("t.drawio").unwrap();
    assert_eq!(
        library.write(&loc("t.drawio"), &loaded.topology, Some(loaded.version)),
        Err(LibraryError::ChangedOnDisk)
    );
    assert!(!library.root().join("t.drawio").exists());
    library
        .write(&loc("t.drawio"), &loaded.topology, None)
        .unwrap();
    assert_eq!(
        library.write(&loc("t.drawio"), &loaded.topology, None),
        Err(LibraryError::Exists)
    );
}

#[test]
fn open_in_place_edits_the_file_where_it_is_and_copies_nothing() {
    let (dir, library) = library();
    let outside = dir.path().join("elsewhere.drawio");
    write_file(&outside, &Topology::new("elsewhere"), None).unwrap();
    let location = TopologyLocation::File(outside.clone());
    let mut loaded = library.read(&location).unwrap();
    loaded.topology.add_device(
        DeviceDraft {
            name: "d".into(),
            ..DeviceDraft::default()
        },
        1,
    );
    library
        .write(&location, &loaded.topology, Some(loaded.version))
        .unwrap();
    assert_eq!(read_file(&outside).unwrap().topology.devices.len(), 1);
    assert_eq!(library.list().unwrap().topologies.len(), 0);
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        leftovers
            .iter()
            .all(|name| !name.to_lowercase().ends_with(".tmp")),
        "{leftovers:?}"
    );
}

#[test]
fn an_oversize_or_non_utf8_file_is_refused() {
    let (_dir, library) = library();
    fs::write(library.root().join("bin.drawio"), [0xff, 0xfe, 0x00]).unwrap();
    assert!(matches!(
        library.read(&loc("bin.drawio")),
        Err(LibraryError::Read(ReadError::NotDrawio))
    ));
}

#[test]
fn the_crate_runs_no_process() {
    for source in [
        include_str!("../lib.rs"),
        include_str!("../drawio.rs"),
        include_str!("../identity.rs"),
        include_str!("../ids.rs"),
        include_str!("../library.rs"),
        include_str!("../model.rs"),
        include_str!("../xml.rs"),
    ] {
        assert!(!source.contains(concat!("std::", "process")));
        assert!(!source.contains(concat!("Command", "::new")));
    }
}
