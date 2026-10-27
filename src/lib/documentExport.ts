import type { Utterance } from "../types";
import { colorForSpeaker, pastelForSpeaker } from "./speakerColor";

// Hours only appear once a recording is long enough to need them.
function clock(seconds: number, withHours: boolean): string {
  const total = Math.max(0, Math.floor(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const mm = withHours ? m.toString().padStart(2, "0") : String(m);
  return `${withHours ? `${h}:` : ""}${mm}:${s.toString().padStart(2, "0")}`;
}

function needsHours(utterances: Utterance[]): boolean {
  return utterances.some((u) => u.end >= 3600);
}

// "[0:14] Speaker 1: text" - one line per utterance, readable anywhere.
export function exportToTxt(utterances: Utterance[]): Blob {
  const hours = needsHours(utterances);
  const body = utterances
    .map((u) => `[${clock(u.start, hours)}] ${u.speaker}: ${u.text}${u.note ? `  (${u.note})` : ""}`)
    .join("\n");
  return new Blob([`${body}\n`], { type: "text/plain" });
}

function csvCell(value: string): string {
  return /[",\r\n]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value;
}

// A leading BOM makes Excel read the file as UTF-8 (otherwise Cyrillic turns to mojibake).
export function exportToCsv(utterances: Utterance[]): Blob {
  const rows = [["start", "end", "speaker", "text", "note"]];
  for (const u of utterances) {
    rows.push([u.start.toFixed(2), u.end.toFixed(2), u.speaker, u.text, u.note ?? ""]);
  }
  const text = rows.map((r) => r.map(csvCell).join(",")).join("\r\n");
  return new Blob(["﻿", text, "\r\n"], { type: "text/csv" });
}

// Machine-readable: times in seconds. Voiceprints and editor flags are internal and left out.
export function exportToJson(utterances: Utterance[], title: string): Blob {
  const data = {
    title,
    utterances: utterances.map((u) => ({
      start: Math.round(u.start * 100) / 100,
      end: Math.round(u.end * 100) / 100,
      speaker: u.speaker,
      text: u.text,
      ...(u.note ? { note: u.note } : {}),
    })),
  };
  return new Blob([JSON.stringify(data, null, 2)], { type: "application/json" });
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

// A single self-contained page; print it from any browser to get a PDF.
export function exportToHtml(utterances: Utterance[], title: string): Blob {
  const hours = needsHours(utterances);
  const rows = utterances
    .map((u) => {
      const note = u.note ? ` <span class="note">(${escapeHtml(u.note)})</span>` : "";
      return `<tr style="background:#${pastelForSpeaker(u.speaker)}">
<td class="time">${clock(u.start, hours)}</td>
<td class="who"><span style="background:${colorForSpeaker(u.speaker)}">${escapeHtml(u.speaker)}</span></td>
<td>${escapeHtml(u.text)}${note}</td>
</tr>`;
    })
    .join("\n");
  const page = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(title)}</title>
<style>
  body { font-family: system-ui, "Segoe UI", Arial, sans-serif; color: #1c1c28; margin: 32px auto; max-width: 900px; padding: 0 16px; }
  h1 { font-size: 20px; font-weight: 600; }
  table { border-collapse: collapse; width: 100%; }
  td { padding: 8px 10px; vertical-align: top; line-height: 1.45; }
  .time { color: #555; white-space: nowrap; font-variant-numeric: tabular-nums; width: 1%; }
  .who { white-space: nowrap; width: 1%; }
  .who span { display: inline-block; padding: 2px 10px; border-radius: 999px; font-size: 13px; font-weight: 600; color: #16162a; }
  .note { color: #666; font-style: italic; }
  tr { break-inside: avoid; }
  @media print { body { margin: 0; max-width: none; } * { -webkit-print-color-adjust: exact; print-color-adjust: exact; } }
</style>
</head>
<body>
<h1>${escapeHtml(title)}</h1>
<table>
${rows}
</table>
</body>
</html>
`;
  return new Blob([page], { type: "text/html" });
}

// Loaded on demand: the Word library is large and only needed for this one export.
export async function exportToDocx(utterances: Utterance[], title: string): Promise<Blob> {
  const { Document, Packer, Paragraph, TextRun, HeadingLevel, ShadingType } = await import("docx");
  const hours = needsHours(utterances);
  const children = [
    new Paragraph({ heading: HeadingLevel.HEADING_1, children: [new TextRun({ text: title })] }),
    ...utterances.map(
      (u) =>
        new Paragraph({
          spacing: { after: 120 },
          children: [
            new TextRun({ text: `${clock(u.start, hours)}  `, color: "666666", size: 20 }),
            new TextRun({
              text: ` ${u.speaker} `,
              bold: true,
              color: "16162A",
              shading: { type: ShadingType.CLEAR, color: "auto", fill: colorForSpeaker(u.speaker).replace("#", "") },
            }),
            new TextRun({ text: `  ${u.text}` }),
            ...(u.note ? [new TextRun({ text: `  (${u.note})`, italics: true, color: "666666" })] : []),
          ],
        })
    ),
  ];
  const doc = new Document({
    title,
    styles: { default: { document: { run: { font: "Arial", size: 22 } } } },
    sections: [{ children }],
  });
  return Packer.toBlob(doc);
}
