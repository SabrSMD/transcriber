import { invoke } from "@tauri-apps/api/core";
import type { HistoryItem, Utterance } from "../types";

// Saved transcripts live in the app's data folder and are read and written by the app's own
// Rust code (see read_history / write_history_item in src-tauri/src/lib.rs).

export async function saveTranscript(item: HistoryItem): Promise<void> {
  await invoke("write_history_item", { id: item.id, json: JSON.stringify(item) });
}

export async function listHistory(): Promise<HistoryItem[]> {
  const files = await invoke<string[]>("read_history");
  const items: HistoryItem[] = [];
  for (const text of files) {
    try {
      const value = normalizeHistoryItem(JSON.parse(text));
      if (value) items.push(value);
    } catch {
      // A damaged file shouldn't hide every other transcript.
    }
  }
  return items.sort((a, b) => b.createdAt.localeCompare(a.createdAt));
}

export async function loadTranscript(id: string): Promise<HistoryItem> {
  const value = normalizeHistoryItem(JSON.parse(await invoke<string>("read_history_item", { id })));
  if (!value) throw new Error("This saved transcript is invalid or from an unsupported version.");
  return value;
}

export async function deleteTranscript(id: string): Promise<void> {
  await invoke("delete_history_item", { id });
}

function normalizeHistoryItem(value: unknown): HistoryItem | null {
  if (!value || typeof value !== "object") return null;
  const item = value as Partial<HistoryItem>;
  if (!(
    typeof item.id === "string" &&
    typeof item.fileName === "string" &&
    typeof item.createdAt === "string" &&
    Array.isArray(item.utterances) &&
    item.utterances.every((u) => {
      if (!u || typeof u !== "object") return false;
      const line = u as Partial<Utterance>;
      return (
        typeof line.speaker === "string" &&
        typeof line.text === "string" &&
        Number.isFinite(line.start) &&
        Number.isFinite(line.end)
      );
    })
  )) return null;
  const utterances = item.utterances as Utterance[];
  return {
    id: item.id,
    fileName: item.fileName,
    // Older history entries predate audioPath. They remain editable/exportable, but playback is
    // unavailable because the original media location was never stored.
    audioPath: typeof item.audioPath === "string" ? item.audioPath : "",
    createdAt: item.createdAt,
    speakerCount:
      typeof item.speakerCount === "number" && Number.isFinite(item.speakerCount)
        ? item.speakerCount
        : new Set(utterances.map((u) => u.speaker)).size,
    durationSeconds:
      typeof item.durationSeconds === "number" && Number.isFinite(item.durationSeconds)
        ? item.durationSeconds
        : utterances.reduce((max, u) => Math.max(max, u.end), 0),
    utterances,
  };
}
