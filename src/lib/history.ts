import { invoke } from "@tauri-apps/api/core";
import type { HistoryItem } from "../types";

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
      items.push(JSON.parse(text) as HistoryItem);
    } catch {
      // A damaged file shouldn't hide every other transcript.
    }
  }
  return items.sort((a, b) => b.createdAt.localeCompare(a.createdAt));
}

export async function loadTranscript(id: string): Promise<HistoryItem> {
  return JSON.parse(await invoke<string>("read_history_item", { id })) as HistoryItem;
}

export async function deleteTranscript(id: string): Promise<void> {
  await invoke("delete_history_item", { id });
}
