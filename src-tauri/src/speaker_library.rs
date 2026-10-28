//! The voice library: named voiceprints kept between sessions (in `speakers.db`), so a speaker
//! named once is recognised in later recordings. The maths lives in `asr_core::voiceprint`.

use asr_core::voiceprint;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::Path;

const TABLE_SQL: &str =
    "CREATE TABLE IF NOT EXISTS voiceprints (name TEXT PRIMARY KEY, embedding BLOB NOT NULL, samples INTEGER NOT NULL)";

#[derive(Serialize)]
pub struct SpeakerInfo {
    pub name: String,
    /// How many recorded lines the stored voice is built from.
    pub samples: i64,
}

fn open(db_path: &str) -> Result<Connection, String> {
    let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
    conn.execute(TABLE_SQL, []).map_err(|e| e.to_string())?;
    Ok(conn)
}

fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn from_blob(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn read_all(conn: &Connection) -> Result<Vec<(String, Vec<f32>, i64)>, String> {
    let mut stmt = conn
        .prepare("SELECT name, embedding, samples FROM voiceprints ORDER BY name COLLATE NOCASE")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, from_blob(&row.get::<_, Vec<u8>>(1)?), row.get::<_, i64>(2)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// For each speaker index of a finished transcription, the library name they match (if any).
/// Never fails the job: a missing or unreadable library just means nobody is recognised.
pub fn name_speakers(db_path: &Path, turns: &[asr_core::Turn]) -> Vec<Option<String>> {
    let speaker_count = turns.iter().map(|t| t.speaker).max().map_or(0, |m| m + 1);
    let Some(path) = db_path.to_str() else { return vec![None; speaker_count] };
    let library: Vec<(String, Vec<f32>)> = match open(path).and_then(|conn| read_all(&conn)) {
        Ok(rows) => rows.into_iter().map(|(name, voice, _)| (name, voice)).collect(),
        Err(_) => return vec![None; speaker_count],
    };
    if library.is_empty() {
        return vec![None; speaker_count];
    }

    let centroids: Vec<Option<Vec<f32>>> = (0..speaker_count)
        .map(|speaker| {
            // Very short lines make poor voiceprints; use lines of at least a second.
            let lines: Vec<&[f32]> = turns
                .iter()
                .filter(|t| t.speaker == speaker && t.end - t.start >= 1.0)
                .filter_map(|t| t.embedding.as_deref())
                .collect();
            if lines.len() < voiceprint::MIN_LINES_TO_MATCH {
                None
            } else {
                voiceprint::centroid(&lines)
            }
        })
        .collect();
    voiceprint::assign(&centroids, &library).into_iter().map(|m| m.map(|m| m.name)).collect()
}

#[tauri::command]
pub fn list_speakers(db_path: String) -> Result<Vec<SpeakerInfo>, String> {
    let conn = open(&db_path)?;
    Ok(read_all(&conn)?.into_iter().map(|(name, _, samples)| SpeakerInfo { name, samples }).collect())
}

/// Teaches the library a voice: `embeddings` are the voiceprints of the lines the user says
/// belong to `name`. Returns how many were used.
#[tauri::command]
pub fn enroll_speaker(db_path: String, name: String, embeddings: Vec<Vec<f32>>) -> Result<usize, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Enter a name.".to_string());
    }
    let refs: Vec<&[f32]> = embeddings.iter().map(|e| e.as_slice()).collect();
    let fresh = voiceprint::centroid(&refs)
        .ok_or_else(|| "There is no voice data for this speaker to learn from.".to_string())?;

    let conn = open(&db_path)?;
    let existing = read_all(&conn)?.into_iter().find(|(n, _, _)| *n == name);
    let (stored, samples) = match existing {
        Some((_, old, count)) if old.len() == fresh.len() => {
            (voiceprint::merge(&old, count as f32, &fresh, refs.len() as f32), count + refs.len() as i64)
        }
        // A new name, or an old voice from a different engine that can't be compared.
        _ => (fresh, refs.len() as i64),
    };
    conn.execute(
        "INSERT INTO voiceprints (name, embedding, samples) VALUES (?1, ?2, ?3)
         ON CONFLICT(name) DO UPDATE SET embedding = excluded.embedding, samples = excluded.samples",
        params![name, to_blob(&stored), samples],
    )
    .map_err(|e| e.to_string())?;
    Ok(refs.len())
}

/// Renames a stored voice; renaming onto an existing name merges the two voices.
#[tauri::command]
pub fn rename_speaker(db_path: String, old_name: String, new_name: String) -> Result<(), String> {
    let new_name = new_name.trim().to_string();
    if new_name.is_empty() || new_name == old_name {
        return Ok(());
    }
    let conn = open(&db_path)?;
    let rows = read_all(&conn)?;
    let Some((_, old_voice, old_samples)) = rows.iter().find(|(n, _, _)| *n == old_name).cloned() else {
        return Ok(());
    };
    let (stored, samples) = match rows.iter().find(|(n, _, _)| *n == new_name) {
        Some((_, other, other_samples)) if other.len() == old_voice.len() => {
            (voiceprint::merge(other, *other_samples as f32, &old_voice, old_samples as f32), other_samples + old_samples)
        }
        _ => (old_voice, old_samples),
    };
    conn.execute("DELETE FROM voiceprints WHERE name IN (?1, ?2)", params![old_name, new_name])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO voiceprints (name, embedding, samples) VALUES (?1, ?2, ?3)",
        params![new_name, to_blob(&stored), samples],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn delete_speaker(db_path: String, name: String) -> Result<(), String> {
    let conn = open(&db_path)?;
    conn.execute("DELETE FROM voiceprints WHERE name = ?1", params![name]).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!("transcriber-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("speakers.db").to_string_lossy().into_owned()
    }

    fn voice(seed: f32) -> Vec<f32> {
        // A unit-ish vector pointing in a direction set by `seed`.
        (0..16).map(|i| ((i as f32 + 1.0) * seed).sin()).collect()
    }

    fn turn(speaker: usize, start: f64, embedding: Vec<f32>) -> asr_core::Turn {
        asr_core::Turn {
            start,
            end: start + 2.0,
            text: "text".into(),
            speaker,
            embedding: Some(embedding),
            confidence: 0.9,
            words: Vec::new(),
        }
    }

    #[test]
    fn enroll_list_merge_rename_delete() {
        let db = temp_db("crud");
        assert_eq!(enroll_speaker(db.clone(), "Romeo".into(), vec![voice(1.0), voice(1.0)]).unwrap(), 2);
        assert!(enroll_speaker(db.clone(), "  ".into(), vec![voice(1.0)]).is_err());
        assert!(enroll_speaker(db.clone(), "Nobody".into(), vec![]).is_err());

        enroll_speaker(db.clone(), "Romeo".into(), vec![voice(1.0)]).unwrap();
        let listed = list_speakers(db.clone()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].name.as_str(), listed[0].samples), ("Romeo", 3));

        enroll_speaker(db.clone(), "Kuro".into(), vec![voice(2.5)]).unwrap();
        rename_speaker(db.clone(), "Kuro".into(), "Romeo".into()).unwrap(); // merge
        let listed = list_speakers(db.clone()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].samples, 4);

        rename_speaker(db.clone(), "Romeo".into(), "Ромео".into()).unwrap();
        assert_eq!(list_speakers(db.clone()).unwrap()[0].name, "Ромео");
        delete_speaker(db.clone(), "Ромео".into()).unwrap();
        assert!(list_speakers(db).unwrap().is_empty());
    }

    #[test]
    fn recognises_a_known_voice_in_a_new_transcript() {
        let db = temp_db("match");
        enroll_speaker(db.clone(), "Romeo".into(), (0..6).map(|_| voice(1.0)).collect()).unwrap();
        enroll_speaker(db.clone(), "Kuro".into(), (0..6).map(|_| voice(4.0)).collect()).unwrap();

        // Speaker 0 sounds like Romeo (slightly different samples), speaker 1 is a stranger.
        let mut turns = Vec::new();
        for i in 0..4 {
            turns.push(turn(0, i as f64 * 3.0, voice(1.0 + 0.01 * i as f32)));
            turns.push(turn(1, i as f64 * 3.0 + 1.5, voice(9.0)));
        }
        let names = name_speakers(std::path::Path::new(&db), &turns);
        assert_eq!(names.len(), 2);
        assert_eq!(names[0].as_deref(), Some("Romeo"));
        assert!(names[1].is_none(), "an unknown voice must stay unnamed, got {:?}", names[1]);
    }

    #[test]
    fn empty_or_missing_library_names_nobody() {
        let names = name_speakers(std::path::Path::new(&temp_db("empty")), &[turn(0, 0.0, voice(1.0))]);
        assert_eq!(names, vec![None]);
    }
}
