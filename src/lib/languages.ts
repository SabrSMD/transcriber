import type { LanguageCode } from "../types";

// Languages the built-in speech engines can transcribe. Russian has its own engine tuned for it
// (GigaAM v3); every other language here is handled by Parakeet v3, which works out for itself
// which of its European languages is being spoken.
export const LANGUAGES: { code: LanguageCode; name: string }[] = [
  { code: "ru", name: "Russian" },
  { code: "en", name: "English" },
  { code: "uk", name: "Ukrainian" },
  { code: "de", name: "German" },
  { code: "fr", name: "French" },
  { code: "es", name: "Spanish" },
  { code: "it", name: "Italian" },
  { code: "pt", name: "Portuguese" },
  { code: "nl", name: "Dutch" },
  { code: "pl", name: "Polish" },
  { code: "cs", name: "Czech" },
  { code: "sk", name: "Slovak" },
  { code: "sl", name: "Slovenian" },
  { code: "hr", name: "Croatian" },
  { code: "bg", name: "Bulgarian" },
  { code: "ro", name: "Romanian" },
  { code: "hu", name: "Hungarian" },
  { code: "el", name: "Greek" },
  { code: "sv", name: "Swedish" },
  { code: "da", name: "Danish" },
  { code: "fi", name: "Finnish" },
  { code: "et", name: "Estonian" },
  { code: "lv", name: "Latvian" },
  { code: "lt", name: "Lithuanian" },
  { code: "mt", name: "Maltese" },
];
