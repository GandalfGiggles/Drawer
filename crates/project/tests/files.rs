//! Everything that is saved has to come back exactly, whatever happens in between.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use brush::{Brush, Kind, Recipe};
use canvas::{Blend, Document, LayerInfo, TILE, Tile, TilePixels, View};
use project::{Desk, ExportAs, OpenError, Saved, export, open, open_picture, save};

const DESK: Desk = Desk {
    view: Some(View { middle: [1234.5, -67.25], zoom: 0.37, angle: 1.5, mirrored: false }),
    brush: Brush {
        kind: Kind::Pencil,
        size: 17.3,
        opacity: 0.4,
        color: [250, 128, 3],
        erases: false,
        smudges: false,
        recipe: Recipe::NEW,
    },
    own: u64::MAX - 5,
};
const OTHER_DESK: Desk = Desk { view: None, brush: Brush::ink(5.0, [0, 0, 0]), own: 0 };

/// A folder for one test, gone afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("drawer-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn files(&self) -> Vec<String> {
        let files = std::fs::read_dir(&self.0).unwrap();
        let mut names: Vec<_> =
            files.map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Pixels with every kind of value, different for each seed.
fn noise(seed: u32, calm: u32) -> TilePixels {
    let mut value = seed.wrapping_mul(747_796_405) | 1;
    let mut pixels = [0; TILE * TILE];
    for (i, pixel) in pixels.iter_mut().enumerate() {
        if (i as u32).is_multiple_of(calm) {
            value ^= value << 13;
            value ^= value >> 17;
            value ^= value << 5;
        }
        *pixel = value;
    }
    pixels
}

fn put(document: &mut Document, layer: usize, index: usize, pixels: &TilePixels) {
    document.layers[layer].tiles.set(index, Some(Tile::from_pixels(pixels)));
}

fn drawing() -> Document {
    let mut document = Document::new(1000, 700).unwrap();
    document.paper = [240, 230, 220];
    document.add_layer(7, "Zweite Ebene \u{1f58c} 'quoted'".to_owned());
    document.add_layer(3, String::new());
    document.active = 1;
    let looks =
        [(true, 1.0, Blend::Normal), (false, 0.3, Blend::Multiply), (true, 0.7, Blend::Screen)];
    for (layer, (shown, opacity, blend)) in document.layers.iter_mut().zip(looks) {
        let locked = !shown;
        layer.info = LayerInfo { shown, opacity, blend, locked, ..layer.info.clone() };
    }
    for index in 0..30 {
        put(&mut document, 0, index, &noise(index as u32, 1 + index as u32 * 9));
    }
    put(&mut document, 1, 47, &noise(99, 5));
    document
}

fn with_folders() -> Document {
    let mut document = drawing();
    document.layers[1].info.clipped = true;
    document.new_folder(3);
    let folder = &mut document.folders[0];
    (folder.name, folder.opacity) = ("L\u{f6}wen".to_owned(), 0.4);
    document
}

fn same(a: &Document, b: &Document) {
    let about = |d: &Document| (d.width(), d.height(), d.paper, d.active, d.layers.len());
    assert_eq!(about(a), about(b));
    assert_eq!(a.folders, b.folders);
    for (a, b) in a.layers.iter().zip(&b.layers) {
        assert_eq!(a.info, b.info);
        for index in 0..a.tiles.len() {
            let pixels = |l: &canvas::Layer| l.tiles.get(index).map(|tile| *tile.pixels());
            let nothing = [0; TILE * TILE];
            assert!(
                pixels(a).unwrap_or(nothing) == pixels(b).unwrap_or(nothing),
                "layer {}, tile {index}",
                a.info.id
            );
        }
    }
}

fn check(document: &Document, desk: &Desk, path: &Path) -> Saved {
    let opened = open(path, OTHER_DESK).unwrap();
    same(document, &opened.document);
    assert_eq!(&opened.desk, desk);
    opened.saved
}

#[test]
fn everything_comes_back() {
    let folder = Folder::new("everything");
    let path = folder.0.join("a drawing \u{e9}\u{1f58c}.drawer");
    let document = drawing();
    save(&document, &DESK, &path, None).unwrap();
    check(&document, &DESK, &path);
    assert_eq!(folder.files().len(), 1, "{:?}", folder.files());
}

/// Whoever doesn't use what is new can still open the drawing in an older Drawer.
#[test]
fn only_clipped_layers_and_folders_need_the_newest_format() {
    let folder = Folder::new("folders");
    let path = folder.0.join("a.drawer");
    let format = || {
        let file = rusqlite::Connection::open(&path).unwrap();
        file.pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0)).unwrap()
    };
    let mut saved = save(&drawing(), &DESK, &path, None).unwrap();
    assert_eq!(format(), 2);
    let mut document = with_folders();
    for _ in 0..2 {
        saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
        check(&document, &DESK, &path);
        assert_eq!((format(), saved.other.is_none()), (3, true));
        document.folders[0].shown = false;
    }
    saved = save(&drawing(), &DESK, &path, Some(&saved)).unwrap();
    check(&drawing(), &DESK, &path);
    assert_eq!((format(), saved.other.is_none()), (2, true));

    // What makes no sense is refused.
    for wrong in [
        "UPDATE folders SET opacity = 7",
        "DELETE FROM folders",
        "INSERT INTO folders VALUES (9, 'empty', 1, 1)",
        "UPDATE layers SET folder = -1",
    ] {
        save(&with_folders(), &DESK, &path, None).unwrap();
        rusqlite::Connection::open(&path).unwrap().execute(wrong, []).unwrap();
        assert!(matches!(open(&path, OTHER_DESK), Err(OpenError::Damaged(_))), "{wrong}");
    }
}

#[test]
fn later_saves_write_only_what_changed() {
    let folder = Folder::new("later");
    let path = folder.0.join("a.drawer");
    let mut document = drawing();
    let mut saved = save(&document, &DESK, &path, None).unwrap();

    put(&mut document, 0, 3, &noise(1000, 3)); // Changed.
    put(&mut document, 2, 5, &noise(1001, 3)); // New.
    document.layers[0].tiles.set(4, None); // Gone.
    put(&mut document, 0, 6, &[0; TILE * TILE]); // Empty, which is as good as gone.
    let layer = document.layers.remove(1); // Another order.
    document.layers.insert(0, layer);
    document.layers[1].info.name = "New name".to_owned();
    saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    check(&document, &DESK, &path);

    // The same goes for a drawing that was opened, not made.
    let mut opened = open(&path, OTHER_DESK).unwrap();
    put(&mut opened.document, 1, 9, &noise(1002, 3));
    let layer = opened.document.layers.remove(2);
    assert_eq!(layer.info.id, 3);
    save(&opened.document, &OTHER_DESK, &path, Some(&opened.saved)).unwrap();
    check(&opened.document, &OTHER_DESK, &path);

    // Now the file is not the one from the last save any more, so everything is written. What
    // somebody else has drawn stays too.
    let saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    check(&document, &DESK, &path);
    let other = folder.0.join("a (other version).drawer");
    assert_eq!(saved.other.as_ref(), Some(&other));
    check(&opened.document, &OTHER_DESK, &other);
    assert_eq!(folder.files(), ["a (other version).drawer", "a.drawer"]);
    // From now on it is the one from the last save again.
    let saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    assert_eq!((saved.other, folder.files().len()), (None, 2));
}

#[test]
fn a_view_that_is_gone_stays_gone() {
    let folder = Folder::new("view");
    let path = folder.0.join("a.drawer");
    let saved = save(&drawing(), &DESK, &path, None).unwrap();
    save(&drawing(), &Desk { view: None, ..DESK }, &path, Some(&saved)).unwrap();
    assert_eq!(open(&path, OTHER_DESK).unwrap().desk.view, None);
}

#[test]
fn a_file_can_disappear_or_be_replaced() {
    let folder = Folder::new("replaced");
    let path = folder.0.join("a.drawer");
    let document = drawing();
    let saved = save(&document, &DESK, &path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    assert_eq!(saved.other, None);
    check(&document, &DESK, &path);
    for name in ["a (other version).drawer", "a (other version 2).drawer"] {
        std::fs::write(&path, "something else").unwrap();
        saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
        check(&document, &DESK, &path);
        let other = folder.0.join(name);
        assert_eq!(std::fs::read(&other).unwrap(), b"something else");
        assert_eq!(saved.other, Some(other));
    }
    // Under another name everything is written too. Whoever chose it knows what was there.
    let other = folder.0.join("b.drawer");
    std::fs::write(&other, "something else").unwrap();
    let saved = save(&document, &DESK, &other, Some(&saved)).unwrap();
    check(&document, &DESK, &other);
    assert_eq!((saved.other, folder.files().len()), (None, 4));
}

/// Two computers that share a folder each save their copy once. Then one takes the place of the
/// other.
#[test]
fn a_copy_that_was_saved_as_often_is_not_taken_for_the_same_file() {
    let folder = Folder::new("as-often");
    let (mine, theirs) = (folder.0.join("a.drawer"), folder.0.join("b.drawer"));
    let mut document = drawing();
    let saved = save(&document, &DESK, &mine, None).unwrap();
    std::fs::copy(&mine, &theirs).unwrap();
    let mut opened = open(&theirs, DESK).unwrap();
    put(&mut opened.document, 0, 0, &noise(10, 1));
    save(&opened.document, &OTHER_DESK, &theirs, Some(&opened.saved)).unwrap();
    put(&mut document, 0, 1, &noise(11, 1));
    let saved = save(&document, &DESK, &mine, Some(&saved)).unwrap();
    // As a program that syncs folders does it.
    std::fs::rename(&theirs, &mine).unwrap();
    put(&mut document, 0, 2, &noise(12, 1));
    let saved = save(&document, &DESK, &mine, Some(&saved)).unwrap();
    check(&document, &DESK, &mine);
    check(&opened.document, &OTHER_DESK, &saved.other.expect("the other version is kept"));
}

/// A program that syncs folders does not ask: its file can arrive in the middle of a save.
#[cfg(unix)]
#[test]
fn a_file_that_arrives_during_a_save_does_not_swallow_it() {
    let folder = Folder::new("arrives");
    let (path, theirs) = (folder.0.join("a.drawer"), folder.0.join("b.drawer"));
    let mut document = drawing();
    let saved = save(&document, &DESK, &path, None).unwrap();
    save(&drawing(), &OTHER_DESK, &theirs, None).unwrap();
    // Somebody who reads holds the save up right before its end, and then the other file comes.
    let reader = rusqlite::Connection::open(&path).unwrap();
    reader.execute_batch("BEGIN; SELECT count(*) FROM info;").unwrap();
    let (from, to) = (theirs, path.clone());
    let sync = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        std::fs::rename(from, to).unwrap();
        drop(reader);
    });
    put(&mut document, 0, 0, &noise(20, 1));
    let saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    sync.join().unwrap();
    check(&document, &DESK, &path);
    check(&drawing(), &OTHER_DESK, &saved.other.expect("the file that arrived is kept"));
}

/// The same while everything is written anew, which takes longer.
#[cfg(unix)]
#[test]
fn a_file_that_arrives_while_everything_is_written_is_kept() {
    let folder = Folder::new("arrives-late");
    let (path, theirs) = (folder.0.join("a.drawer"), folder.0.join("b.drawer"));
    let mut document = Document::new(4000, 2000).unwrap();
    for index in 0..300 {
        put(&mut document, 0, index, &noise(index as u32, 1));
    }
    let saved = save(&drawing(), &DESK, &path, None).unwrap();
    save(&drawing(), &OTHER_DESK, &theirs, None).unwrap();
    let (part, place) = (folder.0.join("a.drawer.part"), path.clone());
    let sync = std::thread::spawn(move || {
        while !part.exists() {
            std::thread::yield_now();
        }
        std::fs::rename(theirs, place).unwrap();
        part.exists()
    });
    let saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    // Otherwise this computer was too busy to try it.
    if sync.join().unwrap() {
        check(&document, &DESK, &path);
        check(&drawing(), &OTHER_DESK, &saved.other.expect("the file that arrived is kept"));
    }
}

/// Two Drawers have the same drawing open, and one waits until the other one is done.
#[test]
fn two_that_save_at_once_do_not_mix() {
    let folder = Folder::new("at-once");
    let path = folder.0.join("a.drawer");
    let mut document = drawing();
    let saved = save(&document, &DESK, &path, None).unwrap();
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE; UPDATE info SET value = 5 WHERE name = 'saves'").unwrap();
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        other.execute_batch("COMMIT").unwrap();
    });
    put(&mut document, 0, 0, &noise(20, 1));
    let saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    other.join().unwrap();
    check(&document, &DESK, &path);
    check(&drawing(), &DESK, &saved.other.expect("the other version is kept"));
}

/// Two Drawers have a file open, and one saves while the other one is still reading it.
#[test]
fn a_file_that_is_saved_while_it_is_read_comes_in_one_piece() {
    let folder = Folder::new("read-while-saved");
    let path = folder.0.join("a.drawer");
    // So many tiles that reading them takes a while.
    let mut document = Document::new(4000, 4000).unwrap();
    document.add_layer(2, String::new());
    let tile = Tile::from_pixels(&noise(1, 64));
    for layer in &mut document.layers {
        for index in 0..layer.tiles.len() {
            layer.tiles.set(index, Some(tile.clone()));
        }
    }
    // The other one saves a little later each time, so that it is in the middle at least once,
    // whatever the computer.
    for wait in [2, 4, 8, 16] {
        let before = save(&document, &DESK, &path, None).unwrap().note();
        let file = path.clone();
        let reading = std::thread::spawn(move || open(&file, DESK).unwrap());
        std::thread::sleep(Duration::from_millis(wait));
        // As a save does it, only quicker: the first tile goes, and the number is new.
        let other = rusqlite::Connection::open(&path).unwrap();
        other
            .execute_batch(
                "BEGIN IMMEDIATE; DELETE FROM tiles WHERE layer = 2 AND row = 0 AND col = 0;
                 UPDATE info SET value = 5 WHERE name = 'saves'; COMMIT",
            )
            .unwrap();
        let opened = reading.join().unwrap();
        // Whichever of the two it got, the number that it keeps is that of the one.
        let got_old = opened.saved.note() == before;
        let first = opened.document.layers[1].tiles.get(0);
        assert_eq!(first.is_some(), got_old, "the tiles of one version and the number of another");
    }
}

/// After a crash there is only a note about the file.
#[test]
fn a_later_run_can_tell_whether_a_file_is_still_the_same() {
    let folder = Folder::new("note");
    let path = folder.0.join("a.drawer");
    let mut document = drawing();
    let note = save(&document, &DESK, &path, None).unwrap().note();
    let known = Saved::from_note(&path, &note).unwrap();
    assert_eq!(known.is_at(&path), Some(true));
    assert_eq!(known.is_at(&folder.0.join("b.drawer")), None);
    put(&mut document, 0, 0, &noise(20, 1));
    let saved = save(&document, &DESK, &path, Some(&known)).unwrap();
    check(&document, &DESK, &path);
    assert_eq!((saved.other, known.is_at(&path)), (None, Some(false)));
    // For whoever still knows the first one, it is somebody else's now.
    let saved = save(&drawing(), &OTHER_DESK, &path, Some(&known)).unwrap();
    check(&drawing(), &OTHER_DESK, &path);
    check(&document, &DESK, &saved.other.expect("the other version is kept"));
    std::fs::write(&path, "something else").unwrap();
    assert_eq!(known.is_at(&path), Some(false));
    for wrong in ["", "5", "a b", "1 2 3"] {
        assert!(Saved::from_note(&path, wrong).is_none(), "{wrong}");
    }
}

/// Some disks count letters and some count bytes. In Hindi a letter needs three.
#[test]
fn the_other_version_of_a_very_long_name_fits_too() {
    for name in ["n".repeat(236), "\u{928}".repeat(78)] {
        let folder = Folder::new("long");
        let path = folder.0.join(format!("{name}.drawer"));
        let saved = save(&drawing(), &DESK, &path, None).unwrap();
        std::fs::write(&path, "something else").unwrap();
        let saved = save(&drawing(), &DESK, &path, Some(&saved)).unwrap();
        check(&drawing(), &DESK, &path);
        let other = saved.other.expect("the other version is kept");
        assert_eq!(std::fs::read(&other).unwrap(), b"something else");
        assert!(other.file_name().unwrap().to_str().unwrap().starts_with(&name[..210]));
    }
}

/// In Finder a drawing can get another name or another folder while it is open.
#[cfg(target_os = "macos")]
#[test]
fn a_drawing_that_was_moved_stays_the_same_file() {
    let folder = Folder::new("moved");
    let mut document = drawing();
    let mut saved = save(&document, &DESK, &folder.0.join("a.drawer"), None).unwrap();
    // After a save, after a save of what has changed, and after opening it.
    for (i, name) in ["ä नया.drawer", "sub/a.drawer", "sub/b.drawer", "c.drawer"].iter().enumerate()
    {
        let (old, new) = (saved.path.clone(), folder.0.join(name));
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::rename(&old, &new).unwrap();
        put(&mut document, 0, i, &noise(2000 + i as u32, 1));
        saved = save(&document, &DESK, &old, Some(&saved)).unwrap();
        assert_eq!(saved.path.canonicalize().unwrap(), new.canonicalize().unwrap());
        assert!(saved.other.is_none() && !old.exists());
        check(&document, &DESK, &new);
        if i == 2 {
            saved = open(&saved.path, DESK).unwrap().saved;
        }
    }
    std::fs::remove_dir(folder.0.join("sub")).unwrap();
    // Another size means that everything is written again, but it is still the same file.
    let (old, small) = (saved.path.clone(), Document::new(300, 200).unwrap());
    std::fs::rename(&old, folder.0.join("d.drawer")).unwrap();
    saved = save(&small, &DESK, &old, Some(&saved)).unwrap();
    assert!(saved.other.is_none() && !old.exists());
    check(&small, &DESK, &saved.path);
    std::fs::rename(&saved.path, &old).unwrap();
    saved = save(&document, &DESK, &saved.path.clone(), Some(&saved)).unwrap();
    assert!(saved.other.is_none());
    assert_eq!(folder.files(), ["c.drawer"]);

    // Out of the trash comes nothing. The drawing is saved where it was.
    let (path, trash) = (saved.path.clone(), folder.0.join(".Trash"));
    std::fs::create_dir(&trash).unwrap();
    std::fs::rename(&path, trash.join("c.drawer")).unwrap();
    let before = std::fs::read(trash.join("c.drawer")).unwrap();
    put(&mut document, 0, 20, &noise(3000, 1));
    saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    assert_eq!(saved.path, path);
    check(&document, &DESK, &path);
    assert_eq!(std::fs::read(trash.join("c.drawer")).unwrap(), before);

    // It was moved, and then became another drawing.
    let new = folder.0.join("d.drawer");
    std::fs::rename(&path, &new).unwrap();
    let other = save(&drawing(), &OTHER_DESK, &folder.0.join("e.drawer"), None).unwrap();
    std::fs::write(&new, std::fs::read(&other.path).unwrap()).unwrap();
    saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    assert_eq!(saved.path, path);
    check(&document, &DESK, &path);
    check(&drawing(), &OTHER_DESK, &new);
}

#[test]
fn unused_space_does_not_pile_up() {
    let folder = Folder::new("space");
    let path = folder.0.join("a.drawer");
    let mut document = Document::new(2000, 2000).unwrap();
    for index in 0..200 {
        put(&mut document, 0, index, &noise(index as u32, 1));
    }
    let mut saved = save(&document, &DESK, &path, None).unwrap();
    let full = std::fs::metadata(&path).unwrap().len();
    for index in 5..200 {
        document.layers[0].tiles.set(index, None);
    }
    for _ in 0..2 {
        saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
    }
    assert!(std::fs::metadata(&path).unwrap().len() < full / 10);
    check(&document, &DESK, &path);
}

#[test]
fn a_save_that_fails_leaves_the_old_file() {
    let folder = Folder::new("fails");
    let nowhere = folder.0.join("no such folder").join("a.drawer");
    assert!(save(&drawing(), &DESK, &nowhere, None).is_err());

    let path = folder.0.join("a.drawer");
    let mut document = drawing();
    let saved = save(&document, &DESK, &path, None).unwrap();
    let old = document.clone();
    put(&mut document, 0, 0, &noise(5555, 1));
    // Another program has the file in its hands.
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let problem = save(&document, &DESK, &path, Some(&saved)).err();
    drop(other);
    if let Some(problem) = problem {
        println!("{problem}");
        check(&old, &DESK, &path);
    } else {
        check(&document, &DESK, &path);
    }
    assert_eq!(folder.files(), ["a.drawer"]);
}

#[cfg(unix)]
#[test]
fn it_says_why_a_file_can_not_be_read_or_written() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("not-allowed");
    let path = folder.0.join("a.drawer");
    save(&drawing(), &DESK, &path, None).unwrap();
    let may = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    may(&path, 0o000);
    for problem in [open(&path, DESK).err(), open_picture(&path).err()] {
        assert_eq!(problem.unwrap().to_string(), "Drawer is not allowed to read this file");
    }
    may(&folder.0, 0o500);
    let problem = save(&drawing(), &DESK, &folder.0.join("b.drawer"), None).err();
    may(&folder.0, 0o700);
    assert_eq!(problem.unwrap().to_string(), "the file or its folder can't be written to");
}

#[test]
fn wrong_files_are_refused_politely() {
    let folder = Folder::new("wrong");
    let path = folder.0.join("a.drawer");
    let result = |path: &Path| open(path, OTHER_DESK).map(|_| ()).unwrap_err();
    assert!(matches!(result(&path), OpenError::NotFound));
    std::fs::write(&path, vec![b'x'; 5000]).unwrap();
    assert!(matches!(result(&path), OpenError::NotADrawing));
    std::fs::write(&path, b"").unwrap();
    assert!(matches!(result(&path), OpenError::NotADrawing));

    let change = |sql: &str| {
        let _ = std::fs::remove_file(&path);
        save(&drawing(), &DESK, &path, None).unwrap();
        rusqlite::Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        result(&path)
    };
    assert!(matches!(change("PRAGMA user_version = 4"), OpenError::Newer));
    for sql in [
        "UPDATE info SET value = 999999 WHERE name = 'width'",
        "UPDATE info SET value = -5 WHERE name = 'height'",
        "UPDATE info SET value = 'x' WHERE name = 'height'",
        "DELETE FROM info WHERE name = 'width'",
        "DELETE FROM layers",
        "UPDATE layers SET id = -1 WHERE id = 7",
        "DELETE FROM layers WHERE id = 1",
        "UPDATE layers SET opacity = 1.5 WHERE id = 7",
        "UPDATE layers SET opacity = 'x' WHERE id = 7",
        "UPDATE layers SET blend = 'dissolve' WHERE id = 7",
        "UPDATE tiles SET row = 5000 WHERE row = 0 AND col = 0",
        "UPDATE tiles SET col = -1 WHERE row = 0 AND col = 0",
        "UPDATE tiles SET pixels = x'00ff00ff' WHERE row = 0 AND col = 0",
        "UPDATE tiles SET pixels = substr(pixels, 100) WHERE row = 1 AND col = 0",
    ] {
        let problem = change(sql);
        assert!(matches!(problem, OpenError::Damaged(_)), "{sql}: {problem:?}");
    }
}

/// Damages a file in many places. It may be refused or open differently, but never crash.
#[test]
fn damaged_bytes_never_crash() {
    let folder = Folder::new("damaged");
    let path = folder.0.join("a.drawer");
    save(&drawing(), &DESK, &path, None).unwrap();
    let good = std::fs::read(&path).unwrap();
    let mut refused = 0;
    for i in 0..60usize {
        let mut bad = good.clone();
        let start = i * 7919 * 31 % (good.len() - 64);
        // Every third time at the beginning, where the important parts are.
        let start = if i % 3 == 0 { start % 8000 } else { start };
        for (j, byte) in bad[start..start + 64].iter_mut().enumerate() {
            *byte = byte.wrapping_add((i * 37 + j * 11) as u8 | 1);
        }
        if i % 5 == 4 {
            bad.truncate(start);
        }
        std::fs::write(&path, bad).unwrap();
        refused += u32::from(open(&path, OTHER_DESK).is_err());
    }
    println!("{refused} of 60 refused");
    assert!(refused > 20);
}

/// Leaves a file as a crash in the middle of a save does: half of the new tiles are in it, and
/// beside it is the journal with what was there before.
fn cut_off(path: &Path) {
    let journal = PathBuf::from(format!("{}-journal", path.display()));
    let file = rusqlite::Connection::open(path).unwrap();
    // With so little memory the changes go to the disk before the end, as in a big save.
    let half = "PRAGMA cache_size = 1; BEGIN IMMEDIATE; UPDATE tiles SET pixels = zeroblob(70000)";
    file.execute_batch(half).unwrap();
    let left = [path, &journal].map(|file| std::fs::read(file).unwrap());
    // This takes it back, so it is put there again.
    drop(file);
    for (file, bytes) in [path, &journal].into_iter().zip(left) {
        std::fs::write(file, bytes).unwrap();
    }
}

/// Opening takes back what a cut-off save has done. Where nothing can be written, it can't.
#[cfg(unix)]
#[test]
fn a_save_that_was_cut_off_and_can_t_be_repaired_is_put_into_words() {
    use std::os::unix::fs::PermissionsExt;
    let may = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    for only_read in ["the file", "the folder", "both"] {
        let folder = Folder::new("cut-off-and-refused");
        let path = folder.0.join("a.drawer");
        save(&drawing(), &DESK, &path, None).unwrap();
        cut_off(&path);
        if only_read != "the folder" {
            may(&path, 0o400);
        }
        if only_read != "the file" {
            may(&folder.0, 0o500);
        }
        let problem = open(&path, DESK).err();
        may(&folder.0, 0o700);
        may(&path, 0o600);
        let words = "its last save was cut off, and here Drawer is not allowed to repair it";
        assert_eq!(problem.unwrap().to_string(), words, "{only_read} can only be read");
        // Nothing is lost.
        check(&drawing(), &DESK, &path);
    }
}

/// The journal of the old file would be put into the new one by whoever opens it next.
#[test]
fn a_save_over_one_that_was_cut_off_stays_whole() {
    let folder = Folder::new("journal");
    let path = folder.0.join("a.drawer");
    save(&drawing(), &DESK, &path, None).unwrap();
    cut_off(&path);
    assert_eq!(folder.files(), ["a.drawer", "a.drawer-journal"]);
    // As after a restore, or Save As: everything is written without a look at the old file.
    let mut new = drawing();
    put(&mut new, 0, 3, &noise(1000, 3));
    save(&new, &DESK, &path, None).unwrap();
    check(&new, &DESK, &path);
    assert_eq!(folder.files(), ["a.drawer"]);
    // The file itself was taken away, and its journal stayed.
    cut_off(&path);
    std::fs::remove_file(&path).unwrap();
    save(&new, &DESK, &path, None).unwrap();
    check(&new, &DESK, &path);
    assert_eq!(folder.files(), ["a.drawer"]);
    // What is left of the old file is no database any more.
    cut_off(&path);
    std::fs::write(&path, b"nothing that can be read").unwrap();
    save(&new, &DESK, &path, None).unwrap();
    check(&new, &DESK, &path);
    assert_eq!(folder.files(), ["a.drawer"]);
}

/// Saves over and over until it is killed. Only runs when the next test starts it.
#[test]
fn saving_forever() {
    let Some(path) = std::env::var_os("DRAWER_TEST_SAVE_FOREVER").map(PathBuf::from) else {
        return;
    };
    let opened = open(&path, OTHER_DESK).unwrap();
    let (mut document, mut saved) = (opened.document, opened.saved);
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(20) {
        let value = document.layers[0].tiles.pixel(0, 0) + 1;
        for index in 0..document.layers[0].tiles.len() {
            // Every tile starts with the same number, the rest makes them big.
            let mut pixels = noise(value + index as u32, 2);
            pixels[0] = value;
            put(&mut document, 0, index, &pixels);
        }
        // Both ways of saving have to survive it.
        let last = (value % 3 != 0).then_some(&saved);
        saved = save(&document, &DESK, &path, last).unwrap();
    }
}

#[test]
fn a_save_that_is_cut_off_loses_nothing() {
    let folder = Folder::new("cut-off");
    let path = folder.0.join("a.drawer");
    let mut document = Document::new(1000, 700).unwrap();
    for index in 0..48 {
        put(&mut document, 0, index, &[0xff00_0001; TILE * TILE]);
    }
    save(&document, &DESK, &path, None).unwrap();
    let mut before = 0xff00_0001;
    let (mut left_over, mut progress) = (0, 0);
    for i in 0..25 {
        let mut other = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "saving_forever"])
            .env("DRAWER_TEST_SAVE_FOREVER", &path)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(120 + i * 13));
        other.kill().unwrap();
        other.wait().unwrap();
        left_over += u32::from(folder.files().len() > 1);
        let tiles = open(&path, OTHER_DESK).unwrap().document.layers[0].tiles.clone();
        let value = tiles.pixel(0, 0);
        for (index, tile) in tiles.filled() {
            assert_eq!(tile.pixels()[0], value, "tile {index}: half of a save");
        }
        assert_eq!(tiles.filled().count(), 48);
        assert!(value >= before, "an old save came back");
        progress += value - before;
        before = value;
    }
    println!("{progress} saves, {left_over} of 25 stops were in the middle of one");
    assert!(progress > 0 && left_over > 0);
}

/// Files from every version have to open forever. When the format changes, add another file
/// with `cargo test -p project -- --ignored write_a_sample` and keep the old ones.
#[test]
fn files_of_every_version_open() {
    let folder = Folder::new("versions");
    let old = include_bytes!("format-1.drawer");
    let path = folder.0.join("a.drawer");
    std::fs::write(&path, old).unwrap();
    // There was only ink then. What the file does not know stays as it was.
    let brush = Brush { size: DESK.brush.size, color: DESK.brush.color, ..OTHER_DESK.brush };
    // Neither did it know more about layers than their names.
    let mut document = drawing();
    for layer in &mut document.layers {
        layer.info = LayerInfo::new(layer.info.id, layer.info.name.clone());
    }
    let saved = check(&document, &Desk { brush, own: 0, ..DESK }, &path);
    // The next save makes a new kind of file of it.
    document.layers[0].info.opacity = 0.5;
    save(&document, &DESK, &path, Some(&saved)).unwrap();
    check(&document, &DESK, &path);

    std::fs::write(&path, include_bytes!("format-2.drawer")).unwrap();
    check(&drawing(), &DESK, &path);
    std::fs::write(&path, include_bytes!("format-3.drawer")).unwrap();
    check(&with_folders(), &DESK, &path);
}

#[test]
fn exported_pictures_look_like_the_drawing() {
    let folder = Folder::new("export");
    let path = folder.0.join("a.png");
    let document = drawing();
    for paper in [true, false] {
        // The second time there is a file already.
        let how = if paper { ExportAs::Paper } else { ExportAs::SeeThrough };
        export(&document, &path, how).unwrap();
        let file = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
        let mut picture = png::Decoder::new(file).read_info().unwrap();
        let mut colors = vec![0; picture.output_buffer_size().unwrap()];
        let info = picture.next_frame(&mut colors).unwrap();
        assert_eq!((info.width, info.height), (1000, 700));
        let parts = if paper { 3 } else { 4 };
        assert_eq!(colors.len(), 1000 * 700 * parts);
        for (x, y) in [(0, 0), (127, 5), (128, 5), (999, 699), (400, 300), (990, 2)] {
            let color = &colors[(y * 1000 + x) * parts..][..parts];
            let seen = document.color_at([x as f64, y as f64]).unwrap();
            if paper {
                assert_eq!(color, seen);
                continue;
            }
            // Put on the paper, it is the same. Not where a layer only makes darker or lighter.
            let part = f32::from(color[3]) / 255.0;
            if document.layers[2].tiles.get(y / TILE * 8 + x / TILE).is_none() {
                for i in 0..3 {
                    let below = f32::from(document.paper[i]) * (1.0 - part);
                    let on_paper = f32::from(color[i]) * part + below;
                    assert!((on_paper - f32::from(seen[i])).abs() <= 1.5, "{x}, {y}");
                }
            }
        }
    }
    assert_eq!(folder.files(), ["a.png"]);
    let nowhere = folder.0.join("no such folder/a.png");
    assert!(export(&document, &nowhere, ExportAs::Paper).is_err());
}

#[test]
fn small_pictures_look_nearly_like_the_drawing() {
    let folder = Folder::new("small");
    let path = folder.0.join("a.jpg");
    let drawing = drawing();
    // Also if the last tiles and the last blocks of the encoder are not full.
    for part in [[0, 0, 1000, 700], [0, 0, 259, 131], [100, 0, 101, 300], [0, 0, 1, 1]] {
        let document = drawing.cropped(part);
        export(&document, &path, ExportAs::Small).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(&[0xff, 0xd8, 0xff]));
        let seen = open_picture(&path).unwrap();
        let size = [document.width(), document.height()];
        assert_eq!([seen.width(), seen.height()], size);
        // Some places everywhere, and all four corners.
        let [right, bottom] = size.map(|side| side - 1);
        let some = (0..3000).map(|i| [i * 7919 % size[0], i * 104_729 % size[1]]);
        let places = some.chain([[0, 0], [right, 0], [0, bottom], [right, bottom]]);
        let differences: Vec<_> = places
            .map(|place| place.map(f64::from))
            .flat_map(|place| {
                let (a, b) = (document.color_at(place).unwrap(), seen.color_at(place).unwrap());
                [0, 1, 2].map(|i| a[i].abs_diff(b[i]))
            })
            .collect();
        let most = differences.iter().max().unwrap();
        let usual = differences.iter().map(|&d| f64::from(d)).sum::<f64>();
        let usual = usual / differences.len() as f64;
        // The sample is noisy, and that is the hardest thing for a JPEG.
        assert!(usual < 4.0 && *most < 60, "{size:?}: {usual} usually, {most} at most");
    }
    assert_eq!(folder.files(), ["a.jpg"]);
    let nowhere = folder.0.join("no such folder/a.jpg");
    assert!(export(&drawing, &nowhere, ExportAs::Small).is_err());
}

#[test]
#[ignore = "writes a new sample file"]
fn write_a_sample() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/new-format.drawer");
    save(&with_folders(), &DESK, &path, None).unwrap();
}

/// Like paint: colors that change slowly, and a little different in every pixel.
fn paint(seed: u32) -> TilePixels {
    let mut pixels = noise(seed, 1);
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let (x, y) = ((i % TILE) as u32, (i / TILE) as u32);
        let color = (seed * 40 + x) & 127 | (((seed * 9 + y) & 127) << 8) | ((x + y) / 4) << 16;
        *pixel = 0xff00_0000 | (color + (*pixel & 0x0003_0303));
    }
    pixels
}

/// `cargo test --release -p project -- --ignored --nocapture how_long`
#[test]
#[ignore = "measures"]
fn how_long_saving_takes() {
    let folder = Folder::new("time");
    // Ink is flat, paint is not. Then how much of each layer is covered.
    for (name, painted, covered) in [
        ("ink, layers half full", false, 2),
        ("paint, layers half full", true, 2),
        ("paint, all full", true, 1),
    ] {
        // The same few tiles again and again, because the whole drawing would need a gigabyte.
        let tiles: Vec<_> = (1..=256)
            .map(|seed| Tile::from_pixels(&if painted { paint(seed) } else { noise(seed, 90) }))
            .collect();
        let mut document = Document::new(4000, 4000).unwrap();
        for layer in 1..20 {
            document.add_layer(100 + layer, format!("Layer {layer}"));
        }
        for (number, layer) in document.layers.iter_mut().enumerate() {
            for index in (0..layer.tiles.len()).filter(|index| (index + number) % covered == 0) {
                layer.tiles.set(index, Some(tiles[(index + number * 7) % tiles.len()].clone()));
            }
        }
        let path = folder.0.join(format!("{name}.drawer"));
        let time = Instant::now();
        let mut saved = save(&document, &DESK, &path, None).unwrap();
        let first = time.elapsed();
        // One long stroke changes about this many tiles.
        let mut later = Vec::new();
        for round in 0..5 {
            for index in 0..60 {
                put(&mut document, 3, index * 17, &paint(1000 + round * 100 + index as u32));
            }
            let time = Instant::now();
            saved = save(&document, &DESK, &path, Some(&saved)).unwrap();
            later.push(time.elapsed().as_millis());
        }
        let time = Instant::now();
        open(&path, OTHER_DESK).unwrap();
        let opened = time.elapsed();
        let size = std::fs::metadata(&path).unwrap().len() / 1_000_000;
        println!(
            "{name}: first {first:?}, after a stroke {later:?} ms, open {opened:?}, {size} MB"
        );
    }
}
