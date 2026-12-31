// Every language the multilingual models accept: Whisper Turbo takes all of
// them, Cohere Transcribe takes all but Hindi and Urdu.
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

/** English name of a language code, for codes outside LANGUAGE_NAMES. */
export function languageName(code: string): string {
  if (LANGUAGE_NAMES[code]) return LANGUAGE_NAMES[code];
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}
