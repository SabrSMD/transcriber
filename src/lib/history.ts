import { invoke } from "@tauri-apps/api/core";
import { BaseDirectory, mkdir, remove, writeTextFile } from "@tauri-apps/plugin-fs";
import type { HistoryItem } from "../types";

const HISTORY_DIR = "history";

async function ensureHistoryDir(): Promise<void> {
  await mkdir(HISTORY_DIR, { baseDir: BaseDirectory.AppData, recursive: true });
}

export async function saveTranscript(item: HistoryItem): Promise<void> {
  await ensureHistoryDir();
  await writeTextFile(`${HISTORY_DIR}/${item.id}.json`, JSON.stringify(item), {
    baseDir: BaseDirectory.AppData,
  });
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
  await remove(`${HISTORY_DIR}/${id}.json`, { baseDir: BaseDirectory.AppData });
}
