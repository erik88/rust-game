//! Re-ordering levels in the level editor: grouping each main level with any
//! attached branch/secret levels (e.g. `level04` + `level04b`), swapping
//! adjacent groups, renumbering IDs and filenames, rewiring main/secret exit
//! destinations, and persisting the affected files safely to disk.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use rustgame::level;
use rustgame::tiles;

use crate::editor::Document;

/// A contiguous slice of [`Document`]s that move together as one unit: a main
/// level plus any immediately following branch levels sharing its number (such
/// as `level04` followed by `level04b`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelGroup {
    pub start: usize,
    pub end: usize,
}

impl LevelGroup {
    pub fn len(self) -> usize {
        self.end - self.start
    }
}

/// Split a level id like `"level04"` -> `Some((4, ""))` or `"level04b"` ->
/// `Some((4, "b"))`. Returns `None` for non-numbered ids.
pub fn parse_level_id(id: &str) -> Option<(u32, &str)> {
    let rest = id.strip_prefix("level")?;
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    let (digits, suffix) = rest.split_at(digits_len);
    let num = digits.parse::<u32>().ok()?;
    Some((num, suffix))
}

/// Partition `docs` into main-level groups, keeping branch levels (like
/// `level04b`) attached to their immediately preceding main level (`level04`).
pub fn level_groups(docs: &[Document]) -> Vec<LevelGroup> {
    let mut groups = Vec::new();
    let mut i = 0;
    while i < docs.len() {
        let start = i;
        i += 1;
        if let Some((num, "")) = parse_level_id(&docs[start].level.id) {
            while i < docs.len() {
                if let Some((n, suffix)) = parse_level_id(&docs[i].level.id)
                    && n == num
                    && !suffix.is_empty()
                {
                    i += 1;
                } else {
                    break;
                }
            }
        }
        groups.push(LevelGroup { start, end: i });
    }
    groups
}

/// Return the group index containing `doc_idx`, if any.
pub fn group_index_for(groups: &[LevelGroup], doc_idx: usize) -> Option<usize> {
    groups
        .iter()
        .position(|g| g.start <= doc_idx && doc_idx < g.end)
}

/// Move `group_idx` by `delta` (`-1` for up, `+1` for down), renumbering IDs,
/// filenames, and exit routing so gameplay order matches the new list order.
///
/// When `persist` is `true`, all affected level files are written safely to
/// disk via a two-phase temp-file swap and marked unmodified.
///
/// Returns `Ok(Some(new_current))` with the updated index of `current`, or
/// `Ok(None)` if the move is out of bounds (e.g. moving the first group up).
pub fn move_group(
    docs: &mut [Document],
    current: usize,
    group_idx: usize,
    delta: isize,
    persist: bool,
) -> Result<Option<usize>, String> {
    let groups = level_groups(docs);
    let target = group_idx as isize + delta;
    if group_idx >= groups.len() || target < 0 || target as usize >= groups.len() || delta == 0 {
        return Ok(None);
    }
    let target = target as usize;
    let (a, b) = if group_idx < target {
        (group_idx, target)
    } else {
        (target, group_idx)
    };
    debug_assert_eq!(b, a + 1, "only adjacent group swaps are supported");

    // Snapshot pre-swap metadata per document.
    struct Meta {
        old_id: String,
        old_path: PathBuf,
        old_next_dest: String,
        was_current: bool,
    }
    let mut meta: Vec<Meta> = Vec::with_capacity(docs.len());
    for (g_idx, g) in groups.iter().enumerate() {
        let old_next_dest = if g_idx + 1 < groups.len() {
            docs[groups[g_idx + 1].start].level.id.clone()
        } else {
            level::END_DEST.to_string()
        };
        for (i, doc) in docs.iter().enumerate().take(g.end).skip(g.start) {
            meta.push(Meta {
                old_id: doc.level.id.clone(),
                old_path: doc.path.clone(),
                old_next_dest: old_next_dest.clone(),
                was_current: i == current,
            });
        }
    }

    // Swap the two adjacent groups in both `docs` and `meta`.
    let range = groups[a].start..groups[b].end;
    let len_a = groups[a].len();
    let len_b = groups[b].len();
    docs[range.clone()].rotate_left(len_a);
    meta[range].rotate_left(len_a);

    // Compute new group spans after swapping `a` and `b`.
    let mut new_groups = groups;
    new_groups[a] = LevelGroup {
        start: new_groups[a].start,
        end: new_groups[a].start + len_b,
    };
    new_groups[b] = LevelGroup {
        start: new_groups[a].end,
        end: new_groups[a].end + len_a,
    };

    // Compute new IDs and paths for every doc in the new order.
    let width = new_groups.len().max(10).to_string().len();
    let mut new_ids: Vec<String> = Vec::with_capacity(docs.len());
    let mut new_paths: Vec<PathBuf> = Vec::with_capacity(docs.len());
    let mut id_map: HashMap<String, String> = HashMap::new();

    for (g_idx, g) in new_groups.iter().enumerate() {
        let num = g_idx + 1;
        for i in g.start..g.end {
            let old_id = &meta[i].old_id;
            let (new_id, new_path) = if let Some((_, suffix)) = parse_level_id(old_id) {
                let id = format!("level{:0width$}{suffix}", num);
                let path = meta[i].old_path.with_file_name(format!("{id}.txt"));
                (id, path)
            } else {
                (old_id.clone(), meta[i].old_path.clone())
            };
            id_map.insert(old_id.clone(), new_id.clone());
            new_ids.push(new_id);
            new_paths.push(new_path);
        }
    }

    // Compute each group's new sequential "next" destination.
    let mut new_next_per_doc: Vec<String> = vec![String::new(); docs.len()];
    for (g_idx, g) in new_groups.iter().enumerate() {
        let next_dest = if g_idx + 1 < new_groups.len() {
            new_ids[new_groups[g_idx + 1].start].clone()
        } else {
            level::END_DEST.to_string()
        };
        for slot in &mut new_next_per_doc[g.start..g.end] {
            *slot = next_dest.clone();
        }
    }

    // Compute updated exit lists and track which documents actually changed.
    let mut new_exits_per_doc: Vec<Vec<level::ExitDoor>> = Vec::with_capacity(docs.len());
    let mut changed: Vec<bool> = Vec::with_capacity(docs.len());
    for i in 0..docs.len() {
        let mut exits = docs[i].level.exits.clone();
        for exit in &mut exits {
            let tile_type = docs[i]
                .level
                .tiles
                .get(exit.tile.1)
                .and_then(|row| row.get(exit.tile.0))
                .copied()
                .unwrap_or(tiles::EMPTY);
            if tile_type == tiles::EXIT && exit.dest == meta[i].old_next_dest {
                exit.dest = new_next_per_doc[i].clone();
            } else if let Some(mapped) = id_map.get(&exit.dest) {
                exit.dest = mapped.clone();
            }
        }
        let is_changed = new_ids[i] != meta[i].old_id
            || new_paths[i] != meta[i].old_path
            || exits != docs[i].level.exits;
        changed.push(is_changed);
        new_exits_per_doc.push(exits);
    }

    // Persist changed files to disk using a safe two-phase temp-file swap
    // BEFORE mutating `docs` in memory, so an I/O error leaves state clean.
    if persist {
        let pid = std::process::id();
        let mut temp_writes: Vec<(PathBuf, PathBuf, usize)> = Vec::new();
        let mut new_path_set: HashSet<PathBuf> = HashSet::new();
        let mut old_paths_to_check: Vec<PathBuf> = Vec::new();

        for i in 0..docs.len() {
            if !changed[i] {
                continue;
            }
            let mut updated_level = docs[i].level.clone();
            updated_level.id = new_ids[i].clone();
            updated_level.exits = new_exits_per_doc[i].clone();
            let content = updated_level.to_text();

            let tmp_path = new_paths[i].with_file_name(format!(".reorder_tmp_{pid}_{i}.txt"));
            if let Err(e) = std::fs::write(&tmp_path, content) {
                for (t, _, _) in &temp_writes {
                    let _ = std::fs::remove_file(t);
                }
                return Err(format!("failed to write '{}': {e}", tmp_path.display()));
            }
            new_path_set.insert(new_paths[i].clone());
            old_paths_to_check.push(meta[i].old_path.clone());
            temp_writes.push((tmp_path, new_paths[i].clone(), i));
        }

        // Remove any old path that is no longer occupied by a new path (e.g.
        // `level04b.txt` when it moves to `level05b.txt`).
        for old_path in old_paths_to_check {
            if !new_path_set.contains(&old_path) && old_path.exists() {
                let _ = std::fs::remove_file(&old_path);
            }
        }

        // Atomically move each temp file into place.
        for (tmp_path, dst_path, _) in &temp_writes {
            if let Err(e) = std::fs::rename(tmp_path, dst_path) {
                return Err(format!(
                    "failed to rename '{}' -> '{}': {e}",
                    tmp_path.display(),
                    dst_path.display()
                ));
            }
        }
    }

    // Apply in-memory updates.
    for i in 0..docs.len() {
        if changed[i] {
            docs[i].level.id = new_ids[i].clone();
            docs[i].path = new_paths[i].clone();
            docs[i].level.exits = new_exits_per_doc[i].clone();
            if persist {
                docs[i].modified = false;
            }
        }
    }

    let new_current = meta
        .iter()
        .position(|m| m.was_current)
        .unwrap_or(current.min(docs.len().saturating_sub(1)));
    Ok(Some(new_current))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustgame::level::LevelData;

    fn make_doc(dir: &std::path::Path, id: &str, name: &str, exits: &[(&str, bool)]) -> Document {
        let mut header = format!("id: {id}\nname: {name}\n");
        let mut row = vec!['.'; 10];
        row[1] = 'P';
        for (idx, (dest, secret)) in exits.iter().enumerate() {
            let x = 4 + idx * 2;
            row[x] = if *secret { 'S' } else { 'E' };
            header.push_str(&format!("exit: {x},0 -> {dest}\n"));
        }
        let grid: String = row.into_iter().collect();
        let text = format!("{header}\n{grid}\n1111111111\n");
        let level = LevelData::parse(&text).unwrap();
        Document {
            path: dir.join(format!("{id}.txt")),
            level,
            modified: false,
        }
    }

    #[test]
    fn groups_keep_branches_attached_to_main_levels() {
        let dir = PathBuf::from("levels");
        let docs = vec![
            make_doc(&dir, "level01", "One", &[("level02", false)]),
            make_doc(
                &dir,
                "level02",
                "Two",
                &[("level03", false), ("level02b", true)],
            ),
            make_doc(&dir, "level02b", "Two B", &[("level03", false)]),
            make_doc(&dir, "level03", "Three", &[("end", false)]),
        ];
        assert_eq!(
            level_groups(&docs),
            vec![
                LevelGroup { start: 0, end: 1 },
                LevelGroup { start: 1, end: 3 },
                LevelGroup { start: 3, end: 4 },
            ]
        );
    }

    #[test]
    fn moving_group_with_branch_renumbers_ids_paths_and_exits() {
        let dir = PathBuf::from("levels");
        let mut docs = vec![
            make_doc(&dir, "level01", "One", &[("level02", false)]),
            make_doc(
                &dir,
                "level02",
                "Two",
                &[("level03", false), ("level02b", true)],
            ),
            make_doc(&dir, "level02b", "Two B", &[("level03", false)]),
            make_doc(&dir, "level03", "Three", &[("level04", false)]),
            make_doc(&dir, "level04", "Four", &[("end", false)]),
        ];

        // Move group 1 (level02 + level02b) down past level03.
        let new_cur = move_group(&mut docs, 1, 1, 1, false).unwrap();
        assert_eq!(new_cur, Some(2));

        let ids: Vec<&str> = docs.iter().map(|d| d.level.id.as_str()).collect();
        let names: Vec<&str> = docs.iter().map(|d| d.level.name.as_str()).collect();
        assert_eq!(ids, vec!["level01", "level02", "level03", "level03b", "level04"]);
        assert_eq!(names, vec!["One", "Three", "Two", "Two B", "Four"]);

        // Check filenames updated.
        assert_eq!(docs[2].path, dir.join("level03.txt"));
        assert_eq!(docs[3].path, dir.join("level03b.txt"));

        // Check exit routing: One -> Three -> Two -> Four -> end,
        // and Two's secret exit -> Two B -> Four.
        assert_eq!(docs[0].level.exits[0].dest, "level02");
        assert_eq!(docs[1].level.exits[0].dest, "level03");
        assert_eq!(docs[2].level.exits[0].dest, "level04");
        assert_eq!(docs[2].level.exits[1].dest, "level03b");
        assert_eq!(docs[3].level.exits[0].dest, "level04");
        assert_eq!(docs[4].level.exits[0].dest, "end");
    }

    #[test]
    fn moving_last_level_up_transfers_end_exit() {
        let dir = PathBuf::from("levels");
        let mut docs = vec![
            make_doc(&dir, "level01", "One", &[("level02", false)]),
            make_doc(&dir, "level02", "Two", &[("end", false)]),
        ];

        let new_cur = move_group(&mut docs, 1, 1, -1, false).unwrap();
        assert_eq!(new_cur, Some(0));
        assert_eq!(docs[0].level.name, "Two");
        assert_eq!(docs[0].level.id, "level01");
        assert_eq!(docs[0].level.exits[0].dest, "level02");
        assert_eq!(docs[1].level.name, "One");
        assert_eq!(docs[1].level.id, "level02");
        assert_eq!(docs[1].level.exits[0].dest, "end");
    }

    #[test]
    fn persist_swaps_files_on_disk_cleanly() {
        let tmp = std::env::temp_dir().join(format!("rustgame_reorder_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let mut docs = vec![
            make_doc(
                &tmp,
                "level01",
                "One",
                &[("level02", false), ("level01b", true)],
            ),
            make_doc(&tmp, "level01b", "One B", &[("level02", false)]),
            make_doc(&tmp, "level02", "Two", &[("end", false)]),
        ];
        for doc in &docs {
            std::fs::write(&doc.path, doc.level.to_text()).unwrap();
        }

        // Move group 0 (One + One B) down to the end.
        move_group(&mut docs, 0, 0, 1, true).unwrap();

        // Old `level01b.txt` should be gone, replaced by `level02b.txt`.
        assert!(!tmp.join("level01b.txt").exists());
        assert!(tmp.join("level01.txt").exists());
        assert!(tmp.join("level02.txt").exists());
        assert!(tmp.join("level02b.txt").exists());

        // Reload via `level::load_dir_entries` and verify everything parses cleanly.
        let reloaded = level::load_dir_entries(tmp.to_str().unwrap()).unwrap();
        assert_eq!(reloaded.len(), 3);
        assert_eq!(reloaded[0].1.id, "level01");
        assert_eq!(reloaded[0].1.name, "Two");
        assert_eq!(reloaded[0].1.exits[0].dest, "level02");
        assert_eq!(reloaded[1].1.id, "level02");
        assert_eq!(reloaded[1].1.name, "One");
        assert_eq!(reloaded[1].1.exits[0].dest, "end");
        assert_eq!(reloaded[1].1.exits[1].dest, "level02b");
        assert_eq!(reloaded[2].1.id, "level02b");
        assert_eq!(reloaded[2].1.name, "One B");
        assert_eq!(reloaded[2].1.exits[0].dest, "end");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
