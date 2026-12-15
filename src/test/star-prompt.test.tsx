import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { openUrl } from "@tauri-apps/plugin-opener";
import { StarPrompt } from "@/components/StarPrompt";
import { useStore } from "@/lib/store";
import { useWhatsNew } from "@/lib/whats-new";
import {
  ASK_AFTER_SESSIONS,
  REPO_URL,
  SNOOZE_MS,
  afterDismiss,
  readStarPrompt,
  shouldAskForStar,
} from "@/lib/star-prompt";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

function withSessions(total_sessions: number) {
  useStore.setState({
    stats: { daily: [], total_words: 0, total_sessions, streak_days: 0, best_day: null, best_words: 0 },
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
  useWhatsNew.setState({ open: false });
  withSessions(ASK_AFTER_SESSIONS);
});
afterEach(() => vi.useRealTimers());

describe("star prompt", () => {
  it("asks only after some use, and at most twice", () => {
    const now = 1_000_000;
    expect(shouldAskForStar({}, ASK_AFTER_SESSIONS - 1, now)).toBe(false);
    expect(shouldAskForStar({}, ASK_AFTER_SESSIONS, now)).toBe(true);
    const once = afterDismiss({}, now);
    expect(shouldAskForStar(once, 50, now + SNOOZE_MS - 1)).toBe(false);
    expect(shouldAskForStar(once, 50, now + SNOOZE_MS)).toBe(true);
    const twice = afterDismiss(once, now + SNOOZE_MS);
    expect(twice.done).toBe(true);
    expect(shouldAskForStar(twice, 500, now + 10 * SNOOZE_MS)).toBe(false);
  });

  it("appears after a moment and opens the repository when starred", () => {
    render(<StarPrompt />);
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
    act(() => vi.advanceTimersByTime(3000));
    fireEvent.click(screen.getByRole("button", { name: "Star on GitHub" }));
    expect(openUrl).toHaveBeenCalledWith(REPO_URL);
    expect(readStarPrompt().done).toBe(true);
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
  });

  it("goes away on Not now and does not come straight back", () => {
    render(<StarPrompt />);
    act(() => vi.advanceTimersByTime(3000));
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    act(() => vi.advanceTimersByTime(10_000));
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
    expect(readStarPrompt().dismissals).toBe(1);
  });

  it("waits for What's new to close", () => {
    useWhatsNew.setState({ open: true });
    render(<StarPrompt />);
    act(() => vi.advanceTimersByTime(3000));
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
  });
});
