import { LazyStore } from "@tauri-apps/plugin-store";
import type { Settings } from "../types";
import { LANGUAGES } from "./languages";

const DEFAULT_SETTINGS: Settings = {
  model: "standard",
  language: "ru",
  speakers: 0,
  vocabulary: "",
  theme: "dark",
};

const store = new LazyStore("settings.json");

export async function getSettings(): Promise<Settings> {
  const saved = await store.get<Record<string, unknown>>("settings");
  const merged = { ...DEFAULT_SETTINGS, ...saved } as Settings & { hfToken?: string };
  // Older versions stored model sizes ("small"/"medium"/"large-v2") and a Hugging Face
  // token. Neither exists anymore: map the model, and drop the token so it no longer
  // sits in plain text on disk (it is removed for good the next time settings save).
  if (merged.model !== "standard" && merged.model !== "maximum") merged.model = "standard";
  if (!LANGUAGES.some((l) => l.code === merged.language)) merged.language = "ru";
  if (typeof merged.speakers !== "number" || merged.speakers < 0) merged.speakers = 0;
  if (typeof merged.vocabulary !== "string") merged.vocabulary = "";
  delete merged.hfToken;
  return merged;
}

export async function saveSettings(settings: Settings): Promise<void> {
  await store.set("settings", settings);
  await store.save();
}
