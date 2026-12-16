import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { JobEvent } from "../types";

function runJob(
  command: string,
  args: Record<string, unknown>,
  onEvent: (event: JobEvent) => void
): { done: Promise<void>; unlisten: () => void } {
  let remove: UnlistenFn | undefined;
  let cancelled = false;
  const done = listen<JobEvent>("job-event", (e) => {
    if (!cancelled) onEvent(e.payload);
  })
    .then(async (unlisten) => {
      remove = unlisten;
      if (cancelled) {
        unlisten();
        return;
      }
      try {
        await invoke(command, args);
      } catch (err) {
        if (!cancelled) onEvent({ type: "error", message: String(err) });
      } finally {
        unlisten();
        remove = undefined;
      }
    })
    .catch((err) => {
      if (!cancelled) onEvent({ type: "error", message: String(err) });
    });
  return {
    done,
    unlisten: () => {
      cancelled = true;
      remove?.();
      remove = undefined;
    },
  };
}

export function transcribeVideo(
  audioPath: string,
  options: { model: string; language: string; speakers: number; vocabulary: string[] },
  onEvent: (event: JobEvent) => void
): { done: Promise<void>; unlisten: () => void } {
  return runJob(
    "run_transcribe",
    {
      audio: audioPath,
      model: options.model,
      language: options.language,
      speakers: options.speakers,
      vocabulary: options.vocabulary,
    },
    onEvent
  );
}

export function cancelJob(): Promise<void> {
  return invoke("cancel_job");
}

export interface SavedSpeaker {
  name: string;
  // How many recorded lines this voice is built from.
  samples: number;
}

export function listSpeakers(dbPath: string): Promise<SavedSpeaker[]> {
  return invoke("list_speakers", { dbPath });
}

export function enrollSpeaker(dbPath: string, name: string, embeddings: number[][]): Promise<number> {
  return invoke("enroll_speaker", { dbPath, name, embeddings });
}

export function renameSpeakerGlobal(dbPath: string, oldName: string, newName: string): Promise<void> {
  return invoke("rename_speaker", { dbPath, oldName, newName });
}

export function deleteSpeakerGlobal(dbPath: string, name: string): Promise<void> {
  return invoke("delete_speaker", { dbPath, name });
}

// Downloads the audio behind a web link (via yt-dlp, fetched on first use) and resolves with the
// local file path. `onProgress` receives live status text and a 0-100 percentage.
export async function downloadUrl(
  url: string,
  // Browser whose saved login yt-dlp may borrow ("" = none); only for sites that demand sign-in.
  browser: string,
  onProgress: (pct: number, message: string) => void
): Promise<string> {
  const unlisten = await listen<{ pct: number; message: string }>("import-event", (e) =>
    onProgress(e.payload.pct, e.payload.message)
  );
  try {
    return await invoke<string>("download_url", { url, browser: browser || null });
  } finally {
    unlisten();
  }
}

export function cancelDownload(): Promise<void> {
  return invoke("cancel_download");
}

export interface AudioInput {
  id: string;
  name: string;
  // True for "everything this computer is playing" rather than a microphone.
  system: boolean;
}

export function listAudioInputs(): Promise<AudioInput[]> {
  return invoke("list_audio_inputs");
}

// Starts recording from `device` (an id from listAudioInputs). Rejects with a readable message
// when the device can't be opened (for example, microphone access denied).
export async function startRecording(
  device: string,
  onLevel: (elapsed: number, level: number) => void
): Promise<UnlistenFn> {
  const unlisten = await listen<{ elapsed: number; level: number }>("record-level", (e) =>
    onLevel(e.payload.elapsed, e.payload.level)
  );
  try {
    await invoke("start_recording", { device });
  } catch (err) {
    unlisten();
    throw err;
  }
  return unlisten;
}

// Stops and resolves with the path of the recorded WAV file.
export function stopRecording(): Promise<string> {
  return invoke("stop_recording");
}
