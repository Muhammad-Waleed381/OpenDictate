import { describe, expect, it } from "vitest";
import { languageChoices } from "@/lib/utils";

const all = ["en", "de", "fr"];

describe("languageChoices", () => {
  it("offers every language for an unknown model or an older backend", () => {
    expect(languageChoices(undefined, all)).toEqual({ codes: all, enabled: true, hint: null });
    expect(languageChoices({ name: "Old" }, all).codes).toEqual(all);
  });

  it("disables the picker for English-only and self-detecting models", () => {
    const english = languageChoices(
      { name: "Parakeet v2", languages: ["en"], language_auto: false, language_forced: false },
      all,
    );
    expect(english.enabled).toBe(false);
    expect(english.hint).toMatch(/English only/);
    const auto = languageChoices(
      { name: "Parakeet v3", languages: ["de", "en"], language_auto: true, language_forced: false },
      all,
    );
    expect(auto.enabled).toBe(false);
    expect(auto.hint).toMatch(/detects/);
  });

  it("lists only what a forced-language model accepts", () => {
    const canary = languageChoices(
      { name: "Canary", languages: ["en", "de", "es", "fr"], language_auto: false, language_forced: true },
      all,
    );
    expect(canary).toEqual({
      codes: ["en", "de", "es", "fr"],
      enabled: true,
      hint: "Canary cannot detect the language; Auto uses English.",
    });
    const nemotron = languageChoices(
      { name: "Nemotron", languages: ["ja"], language_auto: true, language_forced: true },
      all,
    );
    expect(nemotron.hint).toBeNull();
  });
});
