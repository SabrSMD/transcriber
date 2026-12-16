export interface Utterance {
  speaker: string;
  text: string;
  start: number;
  end: number;
  // Manual annotation the user adds in-app (e.g. "(interrupting)",
  // "off-screen") - never set by the engine, only ever edited here and
  // carried into the exported .xlsx's NOTES column.
  note?: string;
  emb?: number[];
  // True once the user assigned this line to a speaker by hand - treated as ground truth.
  locked?: boolean;
  conf?: number;
  words?: { w: string; s: number; e: number; p: number }[];
}

export type JobEvent =
  | { type: "status"; pct: number; message: string }
  | { type: "utterances"; pct: number; data: Utterance[] }
  | { type: "error"; message: string };

export type ModelName = "standard" | "maximum";
export type ThemeMode = "dark" | "light";

// ISO 639-1 code from src/lib/languages.ts (the languages the built-in engine supports).
export type LanguageCode = string;

export interface Settings {
  model: ModelName;
  language: LanguageCode;
  // Number of speakers to look for; 0 = estimate automatically.
  speakers: number;
  // Names and terms to listen for (one per line); helps the Russian engine spell them right.
  vocabulary: string;
  theme: ThemeMode;
}

export interface HistoryItem {
  id: string;
  fileName: string;
  audioPath: string;
  createdAt: string;
  speakerCount: number;
  durationSeconds: number;
  utterances: Utterance[];
}

// A queued/running/finished transcription job. Lives in App-level state (not
// on disk) so it survives switching tabs - the actual result, once done, is
// what gets saved to History; the Job entry itself is just the queue/
// progress bookkeeping around that.
export type JobStatus = "queued" | "running" | "done" | "error" | "cancelled";

export interface TranscribeJob {
  id: string;
  audioPath: string;
  fileName: string;
  model: ModelName;
  language: LanguageCode;
  speakers: number;
  vocabulary: string[];
  status: JobStatus;
  // The finished transcript, kept in memory so "View" never depends on re-reading it from disk.
  result?: HistoryItem;
  progress: { pct: number; message: string } | null;
  seenStages: number[];
  error: string | null;
  createdAt: string;
}
