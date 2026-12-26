import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { WhatsNew } from "@/components/WhatsNew";
import { useStore } from "@/lib/store";
import { compareVersions, readSeenVersion, shouldShowWhatsNew, useWhatsNew, WHATS_NEW } from "@/lib/whats-new";
import packageJson from "../../package.json";
import { settings } from "./fixtures";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

const VERSION = "0.5.1";

beforeEach(() => {
  localStorage.clear();
  useWhatsNew.setState({ open: false });
  useStore.setState({ settings: { ...settings, onboarded: true } });
});

describe("what's new", () => {
  it("compares versions by number, not text", () => {
    expect(compareVersions("0.5.10", "0.5.9")).toBe(1);
    expect(compareVersions("0.5", "0.5.0")).toBe(0);
    expect(compareVersions("0.4.4", "0.5.1")).toBe(-1);
  });

  it("has highlights for the version being shipped", () => {
    expect(WHATS_NEW[packageJson.version]).toBeDefined();
  });

  it("shows only to people who updated to a version with highlights", () => {
    // Updating from a version older than this dialog: nothing stored yet.
    expect(shouldShowWhatsNew(null, VERSION, true)).toBe(true);
    expect(shouldShowWhatsNew("0.5.0", VERSION, true)).toBe(true);
    expect(shouldShowWhatsNew(VERSION, VERSION, true)).toBe(false);
    // A newer version seen before a downgrade.
    expect(shouldShowWhatsNew("0.6.0", VERSION, true)).toBe(false);
    // A fresh install is still onboarding.
    expect(shouldShowWhatsNew(null, VERSION, false)).toBe(false);
    expect(shouldShowWhatsNew(null, "9.9.9", true)).toBe(false);
  });

  it("opens once after an update and stays closed once dismissed", () => {
    const { unmount } = render(<WhatsNew version={VERSION} />);
    expect(screen.getByRole("dialog", { name: `What's new in ${VERSION}` })).toBeInTheDocument();
    for (const { title } of WHATS_NEW[VERSION].highlights) {
      expect(screen.getByText(title)).toBeInTheDocument();
    }
    fireEvent.click(screen.getByRole("button", { name: "Got it" }));
    expect(readSeenVersion()).toBe(__APP_VERSION__);
    unmount();

    localStorage.setItem("od:whats-new-seen", VERSION);
    useWhatsNew.setState({ open: false });
    render(<WhatsNew version={VERSION} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("waits for onboarding on a fresh install", () => {
    useStore.setState({ settings: { ...settings, onboarded: false } });
    render(<WhatsNew version={VERSION} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("keeps each release to a few highlights, which fit the default window", () => {
    for (const notes of Object.values(WHATS_NEW)) {
      expect(notes.highlights.length).toBeGreaterThan(0);
      expect(notes.highlights.length).toBeLessThanOrEqual(4);
    }
  });
});
