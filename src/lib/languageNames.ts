export const LANGUAGE_NAMES: Record<string, string> = {
  ar: "Arabic",
  zh: "Chinese",
  nl: "Dutch",
  en: "English",
  fr: "French",
  de: "German",
  el: "Greek",
  hi: "Hindi",
  it: "Italian",
  ja: "Japanese",
  ko: "Korean",
  pl: "Polish",
  pt: "Portuguese",
  es: "Spanish",
  ur: "Urdu",
  vi: "Vietnamese",
};

// TinyASR also uses script and dialect tags outside standard locale codes.
const tinyLanguageNames: Record<string, string> = {
  "ar-Levantine": "Levantine Arabic", "ar-Gulf": "Gulf Arabic",
  sr_latn: "Serbian (Latin)", "hi-Deva": "Hindi (Devanagari)",
  "mr-Deva": "Marathi (Devanagari)", "ja-Hira": "Japanese (Hiragana)",
  "ja-Kana": "Japanese (Katakana)", "ku-Kurmanji": "Kurdish (Kurmanji)",
  "ku-Sorani": "Kurdish (Sorani)", "no-Bokmål": "Norwegian (Bokmål)",
  "no-Nynorsk": "Norwegian (Nynorsk)", "uz-Latin-Russian": "Uzbek (Latin / Russian)",
};

export function languageName(code: string): string {
  if (tinyLanguageNames[code]) return tinyLanguageNames[code];
  if (LANGUAGE_NAMES[code]) return LANGUAGE_NAMES[code];
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}
