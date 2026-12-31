import { act, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useStore } from "@/lib/store";
import { useTheme } from "@/lib/theme";
import { useRecording } from "@/lib/useRecording";
import { ConfirmDialogHost } from "@/components/ui/confirm-dialog";
import { useToastStore } from "@/components/ui/toast";
import { ModelCard } from "@/components/ModelCard";
import { Onboarding } from "@/components/Onboarding";
import { DockButton } from "@/components/DockButton";
import { MicTest } from "@/components/MicTest";
import { HomeTab } from "@/components/tabs/HomeTab";
import { DictionaryTab } from "@/components/tabs/DictionaryTab";
import { HistoryTab } from "@/components/tabs/HistoryTab";
import { SnippetsTab } from "@/components/tabs/SnippetsTab";
import { SettingsTab } from "@/components/tabs/SettingsTab";
import { DockApp, MainApp } from "@/App";
import { UpdatePrompt, UpdateSettings, useUpdateInstall } from "@/components/UpdatePrompt";
import { HeatmapTab } from "@/components/tabs/HeatmapTab";
import { ModelsTab } from "@/components/tabs/ModelsTab";
import { ModesSettings, parseApps } from "@/components/ModesSettings";
import type { Mode } from "@/lib/api";
import { deferred, model, settings, status } from "./fixtures";
import { activityThresholds, hotkeyRejection, meterValue, wordsWorthLearning } from "@/lib/utils";
import { formatSpan, milestoneCopy, nextMilestone, secondsSaved } from "@/lib/delight";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: ipc.listen }));
// The plugin is an external package, so it does not see the mock above.
vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: (url: string) => ipc.invoke("plugin:opener|open_url", { url }),
  revealItemInDir: (paths: string) => ipc.invoke("plugin:opener|reveal_item_in_dir", { paths }),
}));
const listeners = new Map<string, Set<(event: { payload: unknown }) => void>>();
let unlisteners: ReturnType<typeof vi.fn>[];
function emit(event: string, payload: unknown) {
  act(() => listeners.get(event)?.forEach((listener) => listener({ payload })));
}
function defaultInvoke(command: string, args?: Record<string, unknown>) {
  switch (command) {
    case "search_history": {
      const q = String(args?.query ?? "").toLowerCase();
      return Promise.resolve(useStore.getState().history.filter((e) => e.text.toLowerCase().includes(q)));
    }
    case "get_settings": return Promise.resolve({ ...settings });
    case "models_status": return Promise.resolve({ ...status });
    case "models_catalog": return Promise.resolve(useStore.getState().catalog);
    case "add_dictionary_word": return Promise.resolve(true);
    case "get_mic": return Promise.resolve("mic");
    case "is_recording": return Promise.resolve({ recording: false });
    case "word_stats": return Promise.resolve(null);
    case "stop_recording": return Promise.resolve({ text: "mock transcript", duration_ms: 1200 });
    case "list_mics": return Promise.resolve([{ id: "mic", label: "Microphone" }]);
    case "get_history": case "get_dictionary": case "list_snippets": return Promise.resolve([]);
    default: return Promise.resolve();
  }
}
beforeEach(() => {
  useStore.setState(useStore.getInitialState(), true);
  useStore.setState({ settings: { ...settings }, models: { ...status }, hydrated: true,
    mics: [{ id: "mic", label: "Microphone" }], mic: "mic" });
  useToastStore.setState({ items: [] });
  useUpdateInstall.setState(useUpdateInstall.getInitialState(), true);
  listeners.clear();
  unlisteners = [];
  ipc.invoke.mockImplementation(defaultInvoke);
  ipc.listen.mockImplementation(async (event: string, callback: (event: { payload: unknown }) => void) => {
    const callbacks = listeners.get(event) ?? new Set();
    callbacks.add(callback);
    listeners.set(event, callbacks);
    const unlisten = vi.fn(() => callbacks.delete(callback));
    unlisteners.push(unlisten);
    return unlisten;
  });
});

describe("dictionary imports", () => {
  it("preserves commas in exported text files and counts only newly inserted terms", async () => {
    ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
      cmd === "add_dictionary_word" ? Promise.resolve(args?.word !== "Existing") : defaultInvoke(cmd, args));
    render(<DictionaryTab />);
    const file = { name: "dictionary.txt", text: async () => "Acme, Inc.\r\nExisting\n" };
    await act(async () => { fireEvent.change(screen.getByLabelText("Import"), { target: { files: [file] } }); });
    expect(ipc.invoke).toHaveBeenCalledWith("add_dictionary_word", { word: "Acme, Inc." });
    expect(ipc.invoke).not.toHaveBeenCalledWith("add_dictionary_word", { word: "Acme" });
    expect(useToastStore.getState().items[0]?.message).toBe("Imported 1 term");
  });

  it("reports a read failure and lets the user retry", async () => {
    render(<DictionaryTab />);
    const file = { name: "dictionary.txt", text: async () => { throw new Error("Unreadable file"); } };
    const input = screen.getByLabelText("Import");
    await act(async () => { fireEvent.change(input, { target: { files: [file] } }); });
    expect(useToastStore.getState().items[0]?.message).toContain("Unreadable file");
    expect(ipc.invoke).not.toHaveBeenCalledWith("add_dictionary_word", expect.anything());
  });
});

describe("model lifecycle regressions", () => {
  it("finds TinyASR packs by script and keeps a newly activated pack after search", async () => {
    const tiny = { engine_key: "tinyasr", company: "Telegram", installed: true };
    useStore.setState({ catalog: [
      model("tinyasr-fr-de", { ...tiny, languages: ["fr", "de"] }),
      model("tinyasr-hi-mr-ur", { ...tiny, languages: ["hi", "hi-Deva", "mr", "ur"] }),
    ] });
    render(<ModelCard />);
    const filter = screen.getByPlaceholderText("Filter models");
    const picker = () => screen.getByRole("combobox", { name: /TinyASR language pack/ });
    fireEvent.change(picker(), { target: { value: "tinyasr-fr-de" } });
    fireEvent.change(filter, { target: { value: "Devanagari" } });
    expect(picker()).toHaveValue("tinyasr-hi-mr-ur");
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Use" })); });
    fireEvent.change(filter, { target: { value: "" } });
    expect(picker()).toHaveValue("tinyasr-hi-mr-ur");
  });

  it("groups TinyASR packs and reuses the chosen installation in live mode", async () => {
    const packs = ["en-ru-uk", "fr-de"].map((id) => model("tinyasr-" + id, {
      installed: true, company: "Telegram", engine_key: "tinyasr",
    }));
    useStore.setState({ catalog: packs });
    render(<ModelCard />);
    expect(screen.getAllByRole("button", { name: "Use" })).toHaveLength(1);
    const picker = screen.getByRole("combobox", { name: /TinyASR language pack/ });
    fireEvent.change(picker, { target: { value: "tinyasr-fr-de" } });
    fireEvent.click(screen.getByRole("radio", { name: "While you speak" }));
    fireEvent.click(screen.getByRole("button", { name: "Use" }));
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("set_settings", {
      settings: { engine: "tinyasr", stt_model: "tinyasr-fr-de", tinyasr_live: true },
    }));
  });

  it("uses decimal units for catalog download sizes", () => {
    useStore.setState({ catalog: [model("default", { size_bytes: 104_337_827 })] });
    render(<ModelCard />);
    expect(screen.getByText("104.3 MB")).toBeInTheDocument();
  });

  it("keeps an installed but unsupported speech model out of use", () => {
    useStore.setState({ catalog: [model("unsupported", { installed: true, available: false })] });
    render(<ModelCard />);
    expect(screen.queryByRole("button", { name: "Use" })).toBeNull();
    expect(screen.getByText("Not available on this computer")).toBeInTheDocument();
  });

  it.each(["stt", "llm"] as const)("can update and cancel an installed %s model", async (kind) => {
    const id = kind === "llm" ? "qwen3.5-0.8b" : "whisper-base";
    const install = deferred<void>();
    useStore.setState({ catalog: [model(id, { kind, installed: true, outdated: true })] });
    ipc.invoke.mockImplementation((command: string) => command === "ensure_model" ? install.promise : defaultInvoke(command));
    render(<ModelCard />);
    fireEvent.click(screen.getByRole("button", { name: "Update" }));
    expect(ipc.invoke).toHaveBeenCalledWith("ensure_model", { id });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(ipc.invoke).toHaveBeenCalledWith("cancel_model_download", { id });
    await act(async () => install.reject("cancelled"));
    expect(screen.getByRole("button", { name: "Update" })).toBeEnabled();
  });

  it("cleans up silero-vad-v4 progress when a model finishes installation", () => {
    useStore.setState({ catalog: [model("a")] });
    useStore.getState().addModelProgress({ file: "a", received: 100, total: 100 });
    useStore.getState().addModelProgress({ file: "silero-vad-v4", received: 50, total: 50 });
    expect(useStore.getState().modelProgress.length).toBe(2);

    useStore.getState().finishModel("a");
    expect(useStore.getState().modelProgress).toEqual([]);
  });

  it("B037 retains byte-complete progress until installation is acknowledged", () => {
    useStore.getState().addModelProgress({ file: "a", received: 100, total: 100 });
    expect(useStore.getState().modelProgress).toEqual([expect.objectContaining({ file: "a", received: 100 })]);
  });

  it("B037 ends a cached install with no progress event and refreshes readiness", async () => {
    useStore.setState({ catalog: [model("a")] });
    const install = deferred<void>();
    ipc.invoke.mockImplementation((command: string) => command === "ensure_model" ? install.promise : defaultInvoke(command));
    render(<ModelCard />);
    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    expect(screen.getByText("Connecting…")).toBeInTheDocument();
    await act(async () => install.resolve());
    await waitFor(() => expect(screen.queryByText("Connecting…")).not.toBeInTheDocument());
    expect(ipc.invoke).toHaveBeenCalledWith("models_status");
    expect(ipc.invoke).toHaveBeenCalledWith("models_catalog");
  });

  it("B038 stops Download All after an installation failure", async () => {
    useStore.setState({ catalog: [model("a"), model("b")] });
    const install = deferred<void>();
    ipc.invoke.mockImplementation((command: string) => command === "ensure_model" ? install.promise : defaultInvoke(command));
    render(<ModelCard />);
    fireEvent.click(screen.getByRole("button", { name: /Download all missing/ }));
    await act(async () => install.reject(new Error("network failure")));
    await act(async () => { await Promise.resolve(); });
    expect(ipc.invoke.mock.calls.filter(([command]) => command === "ensure_model")).toEqual([["ensure_model", { id: "a" }]]);
    expect(screen.queryByRole("button", { name: "Cancel all" })).not.toBeInTheDocument();
  });

  it("B037 reports a successful installation as successful when the status refresh fails", async () => {
    useStore.setState({ catalog: [model("a")] });
    ipc.invoke.mockImplementation((command: string) => {
      if (command === "ensure_model") return Promise.resolve();
      if (command === "models_status") return Promise.reject(new Error("IPC timeout"));
      return defaultInvoke(command);
    });
    render(<ModelCard />);
    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("ensure_model", { id: "a" }));
    // A failed refresh must not turn the installation into an error.
    expect(screen.queryByText(/installation failed/i)).not.toBeInTheDocument();
    expect(useStore.getState().modelDownloads).toEqual([]);
  });

  it("B037 never marks a dependency that has no installation as cancelling", async () => {
    // The VAD model is a dependency of an installation; it is not registered
    // separately, so cancelling it is never acknowledged.
    ipc.invoke.mockImplementation((command: string) => command === "cancel_model_download" ? Promise.resolve() : defaultInvoke(command));
    await act(async () => { await useStore.getState().cancelModel("silero-vad-v4"); });
    expect(useStore.getState().cancellingModels).toEqual([]);
  });

  it("B037 refreshes status and an already loaded catalog on models-ready", async () => {
    useStore.setState({ catalog: [model("a")] });
    render(<DockApp />);
    await act(async () => {});
    emit("models-ready", { file: "a" });
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("models_catalog"));
    expect(ipc.invoke).toHaveBeenCalledWith("models_status");
  });

  it("loads the catalog and queues the benchmark only when Models opens", async () => {
    window.history.replaceState(null, "", "/");
    ipc.invoke.mockImplementation((command: string) => command === "models_catalog"
      ? Promise.resolve([model("parakeet-unified-en-0.6b-int8-streaming-560ms", { installed: true })])
      : defaultInvoke(command));
    render(<MainApp />);
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("models_status"));
    expect(ipc.invoke).not.toHaveBeenCalledWith("models_catalog");
    expect(ipc.invoke).not.toHaveBeenCalledWith("benchmark_streaming");
    fireEvent.click(screen.getByRole("button", { name: "Models" }));
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("benchmark_streaming"));
    expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "models_catalog")).toHaveLength(1);
    window.history.replaceState(null, "", "/");
  });

  it("B039 does not advance onboarding for an unrelated installation", async () => {
    // The selected STT model is installed and matches the configured engine,
    // so the gate is open for the right reason. An unrelated installation
    // must not be what opens it — and it must not close it either.
    useStore.setState({
      catalog: [model(settings.stt_model, { installed: true })],
      models: { ...status, stt_ready: true },
    });
    render(<Onboarding />);
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("button", { name: "Next" })).toBeEnabled();
    emit("models-ready", { file: "caption-model" });
    await act(async () => {});
    expect(screen.queryByRole("button", { name: "Done" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Next" })).toBeEnabled();
  });

  it("B039 keeps Next disabled while the selected STT model is not installed", async () => {
    useStore.setState({
      catalog: [model(settings.stt_model, { installed: false })],
      models: { ...status, stt_ready: true },
    });
    render(<Onboarding />);
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
    emit("models-ready", { file: "caption-model" });
    await act(async () => {});
    expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
  });

  it("B039 enables Next after explicitly selecting an installed STT model", async () => {
    let saved = { ...settings };
    useStore.setState({ catalog: [model(settings.stt_model), model("installed", { installed: true })] });
    ipc.invoke.mockImplementation((command: string, args?: { settings: Partial<typeof settings> }) => {
      if (command === "set_settings") { saved = { ...saved, ...args?.settings }; return Promise.resolve(); }
      if (command === "get_settings") return Promise.resolve(saved);
      return defaultInvoke(command);
    });
    render(<Onboarding />);
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Use" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Next" })).toBeEnabled());
    expect(useStore.getState().settings?.stt_model).toBe("installed");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("button", { name: "Done" })).toBeInTheDocument();
  });

  it("B040 allows selecting unmeasured streaming models despite a slow CPU benchmark", () => {
    useStore.setState({ catalog: [model("unmeasured", { installed: true, streaming: true })],
      models: { ...status, streaming_rtf_x100: 250 } });
    render(<ModelCard />);
    fireEvent.click(screen.getByRole("radio", { name: "While you speak" }));
    expect(screen.getByRole("button", { name: "Use" })).toBeEnabled();
  });

  it("B040 scopes the CPU advisory to the measured Parakeet model and keeps GPU choices available", () => {
    useStore.setState({
      catalog: [model("parakeet-unified-en-0.6b-int8-streaming-560ms", { installed: true, streaming: true })],
      models: { ...status, streaming_rtf_x100: 250 },
    });
    render(<ModelCard />);
    fireEvent.click(screen.getByRole("radio", { name: "While you speak" }));
    expect(screen.getByText(/Parakeet CPU benchmark/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use" })).toBeEnabled();
    act(() => useStore.setState({ models: { ...status, streaming_rtf_x100: 250, gpu_active: true } }));
    expect(screen.queryByText(/Parakeet CPU benchmark/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use" })).toBeEnabled();
  });

  describe("update checker", () => {
    const newer = { current_version: "0.3.3", latest_version: "0.4.0", update_available: true };
    const latest = { current_version: "0.3.3", latest_version: "0.3.3", update_available: false };
    const withUpdate = (reply: () => Promise<unknown>) =>
      ipc.invoke.mockImplementation((cmd: string) =>
        cmd === "check_for_update" ? reply() : defaultInvoke(cmd));

    it("shows a popup when the app opens on an older version, and Later hides it", async () => {
      withUpdate(() => Promise.resolve(newer));
      render(<UpdatePrompt />);
      const popup = await screen.findByRole("complementary", { name: "Update available" });
      expect(popup).toHaveTextContent("Version 0.4.0 is out. You have 0.3.3.");
      fireEvent.click(within(popup).getByRole("button", { name: "Download" }));
      expect(ipc.invoke).toHaveBeenCalledWith("open_update_page");
      fireEvent.click(within(popup).getByRole("button", { name: "Later" }));
      expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
    });

    it("installs in place when this copy can update itself, and falls back to the page on failure", async () => {
      const installable = { ...newer, can_install: true, download_size: 1000 };
      let reject: (e: Error) => void = () => {};
      ipc.invoke.mockImplementation((cmd: string) => {
        if (cmd === "check_for_update") return Promise.resolve(installable);
        if (cmd === "install_update") return new Promise((_, r) => (reject = r));
        return defaultInvoke(cmd);
      });
      render(<UpdatePrompt />);
      const popup = await screen.findByRole("complementary", { name: "Update available" });
      expect(within(popup).queryByRole("button", { name: "Download" })).not.toBeInTheDocument();
      fireEvent.click(within(popup).getByRole("button", { name: "Update now" }));
      expect(ipc.invoke).toHaveBeenCalledWith("install_update");
      // While it runs there is nothing to click, only progress.
      expect(await within(popup).findByText("Downloading…")).toBeInTheDocument();
      expect(within(popup).queryByRole("button", { name: "Later" })).not.toBeInTheDocument();
      await act(async () => reject(new Error("the download did not match its checksum")));
      expect(await within(popup).findByRole("alert")).toHaveTextContent("checksum");
      fireEvent.click(within(popup).getByRole("button", { name: "Download" }));
      expect(ipc.invoke).toHaveBeenCalledWith("open_update_page");
    });

    it("offers Download and install in Settings only when the update can be installed", async () => {
      useStore.setState({ settings });
      withUpdate(() => Promise.resolve({ ...newer, can_install: true }));
      render(<UpdateSettings />);
      fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
      fireEvent.click(await screen.findByRole("button", { name: "Download and install" }));
      expect(ipc.invoke).toHaveBeenCalledWith("install_update");
    });

    it("stays silent when up to date or when the check fails", async () => {
      withUpdate(() => Promise.resolve(latest));
      const { unmount } = render(<UpdatePrompt />);
      await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("check_for_update"));
      expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
      unmount();
      withUpdate(() => Promise.reject(new Error("offline")));
      render(<UpdatePrompt />);
      await act(async () => {});
      expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
    });

    it("reports each outcome of a manual check in Settings", async () => {
      useStore.setState({ settings });
      withUpdate(() => Promise.reject(new Error("offline")));
      render(<UpdateSettings />);
      fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
      expect(await screen.findByText(/Could not check/)).toBeInTheDocument();
      withUpdate(() => Promise.resolve(latest));
      fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
      expect(await screen.findByText("You have the latest version, 0.3.3.")).toBeInTheDocument();
      withUpdate(() => Promise.resolve(newer));
      fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
      expect(await screen.findByText(/Version 0.4.0 is available/)).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Download" })).toBeInTheDocument();
    });

    it("does not ask at all once automatic checks are off", async () => {
      const off = { ...settings, check_updates: false };
      ipc.invoke.mockImplementation((cmd: string) => {
        if (cmd === "get_settings") return Promise.resolve(off);
        return cmd === "check_for_update" ? Promise.resolve(newer) : defaultInvoke(cmd);
      });
      useStore.setState({ settings: off });
      ipc.invoke.mockClear();
      render(<MainApp />);
      await act(async () => {});
      expect(ipc.invoke).not.toHaveBeenCalledWith("check_for_update");
    });
  });

  it("B006 prevents a selected model change during recording", () => {
    useStore.setState({ recording: true, catalog: [model("other", { installed: true })] });
    render(<ModelCard />);
    expect(screen.getByRole("button", { name: "Use" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Delete" })).toBeDisabled();
  });

  it("B038 waits for extraction before starting the next Download All item", async () => {
    useStore.setState({ catalog: [model("a"), model("b")] });
    const first = deferred<void>();
    const second = deferred<void>();
    ipc.invoke.mockImplementation((command: string, args?: { id: string }) =>
      command === "ensure_model" ? (args?.id === "a" ? first.promise : second.promise) : defaultInvoke(command));
    render(<ModelCard />);
    fireEvent.click(screen.getByRole("button", { name: /Download all missing/ }));
    act(() => useStore.getState().addModelProgress({ file: "a", received: 100, total: 100 }));
    expect(screen.getByText("Installing…")).toBeInTheDocument();
    await act(async () => { await Promise.resolve(); });
    expect(ipc.invoke.mock.calls.filter(([command]) => command === "ensure_model")).toHaveLength(1);
    await act(async () => first.resolve());
    expect(ipc.invoke).toHaveBeenCalledWith("ensure_model", { id: "b" });
    await act(async () => second.resolve());
    expect(screen.queryByRole("button", { name: "Cancel all" })).not.toBeInTheDocument();
  });

  it("B037 keeps cancellation busy until worker cleanup settles", async () => {
    useStore.setState({ catalog: [model("a"), model("b")] });
    const install = deferred<void>();
    ipc.invoke.mockImplementation((command: string) => command === "ensure_model" ? install.promise : defaultInvoke(command));
    render(<ModelCard />);
    fireEvent.click(screen.getByRole("button", { name: /Download all missing/ }));
    fireEvent.click(screen.getByRole("button", { name: "Cancel all" }));
    await act(async () => {});
    expect(screen.getByRole("button", { name: "Cancelling…" })).toBeDisabled();
    expect(useStore.getState().modelDownloads).toEqual(["a"]);
    await act(async () => install.reject("Download cancelled"));
    expect(useStore.getState().modelDownloads).toEqual([]);
    expect(ipc.invoke.mock.calls.filter(([command]) => command === "ensure_model")).toHaveLength(1);
  });

  it("B037 preserves an installing model across ModelCard remounts", async () => {
    useStore.setState({ catalog: [model("a")] });
    const install = deferred<void>();
    ipc.invoke.mockImplementation((command: string) => command === "ensure_model" ? install.promise : defaultInvoke(command));
    const view = render(<ModelCard />);
    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    view.unmount();
    render(<ModelCard />);
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
    await act(async () => install.resolve());
    expect(screen.queryByText("Connecting…")).not.toBeInTheDocument();
  });

  it("points the CPU build to the CUDA version instead of offering GPU modes it cannot use", async () => {
    useStore.setState({ models: { ...status, gpu_build: false } });
    render(<SettingsTab />);
    expect(screen.queryByRole("combobox", { name: "GPU acceleration" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Get the CUDA version" }));
    // All releases, not /latest: the newest release may have no CUDA build.
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("plugin:opener|open_url", {
      url: "https://github.com/Muhammad-Waleed381/OpenDictate/releases",
    }));
  });

  it("offers Off, Auto and CUDA in the CUDA build, defaulting to Auto", async () => {
    useStore.setState({ models: { ...status, gpu_build: true }, settings: { ...settings, gpu: "" } });
    render(<SettingsTab />);
    const gpu = screen.getByRole("combobox", { name: "GPU acceleration" });
    expect(gpu).toHaveTextContent("Auto");
    fireEvent.click(gpu);
    expect(await screen.findByRole("option", { name: "CUDA (NVIDIA)" })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: /CoreML/ })).not.toBeInTheDocument();
  });

  it("offers Vulkan but not CUDA in the Vulkan build", async () => {
    useStore.setState({ models: { ...status, gpu_build: false, vulkan_build: true }, settings: { ...settings, gpu: "vulkan" } });
    render(<SettingsTab />);
    const gpu = screen.getByRole("combobox", { name: "GPU acceleration" });
    expect(gpu).toHaveTextContent("Vulkan");
    fireEvent.click(gpu);
    expect(await screen.findByRole("option", { name: "Auto" })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: "CUDA (NVIDIA)" })).not.toBeInTheDocument();
  });

  it("lists every language Cohere Transcribe accepts", async () => {
    render(<SettingsTab />);
    fireEvent.click(screen.getByRole("combobox", { name: "Language" }));
    for (const name of ["Arabic", "Chinese", "Dutch", "Greek", "Japanese", "Korean", "Polish", "Vietnamese", "Urdu", "Hindi"]) {
      expect(await screen.findByRole("option", { name })).toBeInTheDocument();
    }
  });

  it("offers the KWS download instead of failing when Handsfree is enabled without it", async () => {
    let ready = false;
    useStore.setState({ catalog: [model("kws-zipformer-gigaspeech-3.3m-2024-01-01", { kind: "kws", size_bytes: 17_626_723 })] });
    ipc.invoke.mockImplementation((command: string) => {
      if (command === "ensure_model") { ready = true; return Promise.resolve(); }
      if (command === "models_status") return Promise.resolve({ ...status, kws_ready: ready });
      return defaultInvoke(command);
    });
    render(<SettingsTab />);
    fireEvent.click(document.getElementById("handsfree-mode")!);
    expect(ipc.invoke).not.toHaveBeenCalledWith("set_settings", expect.anything());
    const download = await screen.findByRole("button", { name: "Download model (17.6 MB)" });
    await act(async () => { fireEvent.click(download); });
    await waitFor(() =>
      expect(ipc.invoke).toHaveBeenCalledWith(
        "set_settings",
        expect.objectContaining({ settings: expect.objectContaining({ handsfree_mode: true }) }),
      ),
    );
  });

  it("cannot rebind the hotkey unless capture is active", async () => {
    render(<SettingsTab />);
    expect(screen.queryByLabelText("Press a key combination")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Capture" }));
    const input = await screen.findByLabelText("Press a key combination");
    await act(async () => {
      fireEvent.keyDown(input, { key: "˚", code: "KeyK", altKey: true, ctrlKey: true });
    });
    expect(ipc.invoke).toHaveBeenCalledWith("set_settings", { settings: { hotkey: "ctrl+alt+k" } });
    await waitFor(() => expect(screen.queryByLabelText("Press a key combination")).toBeNull());
  });

  it("reloads the saved wake phrases so they survive leaving the tab", async () => {
    useStore.setState({ settings: { ...settings, handsfree_mode: true, wake_words: "computer" } });
    ipc.invoke.mockImplementation((command: string) =>
      command === "get_settings"
        ? Promise.resolve({ ...settings, handsfree_mode: true, wake_words: "hey there" })
        : defaultInvoke(command));
    render(<SettingsTab />);
    fireEvent.change(document.getElementById("wake-words")!, { target: { value: "hey   there" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save" })); });
    expect(useStore.getState().settings?.wake_words).toBe("hey there");
  });

  it("treats a cancelled download as cancelled rather than failed", async () => {
    const install = deferred<void>();
    ipc.invoke.mockImplementation((command: string) =>
      command === "ensure_model" ? install.promise : defaultInvoke(command));
    const download = useStore.getState().downloadModel("some-model");
    await act(async () => { await useStore.getState().cancelModel("some-model"); });
    await act(async () => install.reject("model download cancelled"));
    await expect(download).resolves.toBe(false);
  });

  it("follows the system theme unless the user chose otherwise", () => {
    expect(useTheme.getState().pref).toBe("system");
  });

  it("does not carry an old audio level into the next recording", () => {
    useStore.setState({ level: 0.4, recording: true });
    useStore.getState().setRecording(false);
    expect(useStore.getState().level).toBe(0);
  });

  it("B037 only declares KWS ready after completed installation and status refresh", async () => {
    useStore.setState({ settings: { ...settings, handsfree_mode: true } });
    const install = deferred<void>();
    let ready = false;
    ipc.invoke.mockImplementation((command: string) => {
      if (command === "ensure_model") return install.promise;
      if (command === "models_status") return Promise.resolve({ ...status, kws_ready: ready });
      return defaultInvoke(command);
    });
    render(<SettingsTab />);
    fireEvent.click(screen.getByRole("button", { name: "Download model" }));
    act(() => useStore.getState().addModelProgress({ file: "kws-zipformer-gigaspeech-3.3m-2024-01-01", received: 100, total: 100 }));
    expect(screen.getByRole("button", { name: "Downloading..." })).toBeDisabled();
    expect(useToastStore.getState().items.some((item) => item.kind === "success")).toBe(false);
    ready = true;
    await act(async () => install.resolve());
    expect(useStore.getState().models?.kws_ready).toBe(true);
    expect(useStore.getState().modelProgress).toEqual([]);
    expect(useToastStore.getState().items.some((item) => item.message.includes("downloaded and ready"))).toBe(true);
  });
});

describe("session and listener regressions", () => {
  it("B006 shares the recording lock between hook instances", async () => {
    const start = deferred<void>();
    ipc.invoke.mockImplementation((command: string) => command === "start_recording" ? start.promise : defaultInvoke(command));
    const first = renderHook(useRecording);
    const second = renderHook(useRecording);
    act(() => { void first.result.current.toggle(); void second.result.current.toggle(); });
    expect(ipc.invoke.mock.calls.filter(([command]) => command === "start_recording")).toHaveLength(1);
    await act(async () => start.resolve());
  });

  it("B006 does not overwrite newer recording events with a pending start response", async () => {
    const start = deferred<void>();
    ipc.invoke.mockImplementation((command: string) => command === "start_recording" ? start.promise : defaultInvoke(command));
    const hook = renderHook(useRecording);
    act(() => { void hook.result.current.toggle(); });
    act(() => { useStore.getState().setRecording(true); useStore.getState().setRecording(false); });
    await act(async () => start.resolve());
    expect(useStore.getState().recording).toBe(false);
  });

  it("B006 keeps a native recording event newer than refreshAll's snapshot", async () => {
    const snapshot = deferred<{ recording: boolean }>();
    ipc.invoke.mockImplementation((command: string) => command === "is_recording" ? snapshot.promise : defaultInvoke(command));
    const refresh = useStore.getState().refreshAll();
    await act(async () => {});
    act(() => useStore.getState().setRecording(true));
    await act(async () => { snapshot.resolve({ recording: false }); await refresh; });
    expect(useStore.getState().recording).toBe(true);
  });

  it("shows the native recording timing alongside live captions and resets it on stop", async () => {
    window.history.replaceState(null, "", "/");
    render(<MainApp />);
    await waitFor(() => expect(listeners.get("recording-changed")?.size).toBeTruthy());
    emit("recording-changed", { recording: true, feedback: "after_stop" });
    emit("partial", { text: "A live caption", streaming: true });
    expect(screen.getByText("Text appears after you stop.")).toBeInTheDocument();
    expect(screen.getByText("“A live caption”")).toBeInTheDocument();

    emit("recording-changed", { recording: false });
    expect(screen.queryByText("Text appears after you stop.")).not.toBeInTheDocument();
    emit("recording-changed", { recording: true, feedback: "pauses" });
    expect(screen.getByText("Transcribing as you pause.")).toBeInTheDocument();
    emit("recording-changed", { recording: true, feedback: "live" });
    expect(screen.getByText("Typing as you speak.")).toBeInTheDocument();
  });

  it("B006 ignores an old stop result after a newer native session has opened and closed", async () => {
    useStore.getState().setRecording(true);
    const stop = deferred<{ text: string; duration_ms: number }>();
    ipc.invoke.mockImplementation((command: string) => command === "stop_recording" ? stop.promise : defaultInvoke(command));
    const hook = renderHook(useRecording);
    act(() => { void hook.result.current.toggle(); });
    act(() => {
      useStore.getState().setRecording(false);
      useStore.getState().setRecording(true);
      useStore.getState().setRecording(false);
    });
    await act(async () => stop.resolve({ text: "old session", duration_ms: 10 }));
    expect(useStore.getState().lastResult).toBeNull();
  });

  it("B006 clears the microphone-test mode when a start fails after a native event", async () => {
    // A native `recording-changed` event lands while the start is in flight
    // and bumps the revision. The failed start must still clear the mode,
    // otherwise the Record button stays disabled forever.
    const start = deferred<void>();
    ipc.invoke.mockImplementation((command: string) => command === "start_recording" ? start.promise : defaultInvoke(command));
    const hook = renderHook(useRecording);
    act(() => { void useStore.getState().startRecording("test").catch(() => {}); });
    act(() => { useStore.getState().setRecording(true); });
    await act(async () => start.reject(new Error("a dictation session is already active")));
    expect(useStore.getState().recordingMode).toBeNull();
    expect(hook.result.current.busy).toBe(false);
  });

  it("B001 refuses a microphone test while dictation is active", () => {
    useStore.getState().setRecording(true);
    render(<MicTest />);
    expect(screen.getByRole("button", { name: "Start" })).toBeDisabled();
  });

  it("B001 performs a microphone-only test without publishing a dictation result", async () => {
    ipc.invoke.mockImplementation((command: string) => command === "stop_recording"
      ? Promise.resolve({ text: "Microphone detected audio", duration_ms: 100 }) : defaultInvoke(command));
    render(<MicTest />);
    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    await act(async () => {});
    expect(ipc.invoke).toHaveBeenCalledWith("start_recording", { mode: "test" });
    expect(ipc.invoke).not.toHaveBeenCalledWith("cancel_recording");
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await act(async () => {});
    expect(useStore.getState().lastResult).toBeNull();
    expect(screen.getByRole("button", { name: "Start" })).toBeEnabled();
  });

  it("B006 resets the mic-test control when a native cancellation closes the session", async () => {
    render(<MicTest />);
    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    await act(async () => {});
    act(() => useStore.getState().setRecording(false));
    expect(screen.getByRole("button", { name: "Start" })).toBeEnabled();
  });

  it("B006 does not let an old mic-test control stop a new dictation session", async () => {
    render(<MicTest />);
    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    await act(async () => {});
    act(() => { useStore.getState().setRecording(false); useStore.getState().setRecording(true); });
    expect(screen.getByRole("button", { name: "Start" })).toBeDisabled();
  });

  it("B006 cancels a pending mic-test start on unmount without restoring stale recording state", async () => {
    const start = deferred<void>();
    ipc.invoke.mockImplementation((command: string) => command === "start_recording" ? start.promise : defaultInvoke(command));
    const view = render(<MicTest />);
    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    view.unmount();
    await act(async () => {});
    expect(ipc.invoke).toHaveBeenCalledWith("cancel_recording");
    await act(async () => start.resolve());
    expect(useStore.getState().recording).toBe(false);
  });

  it("B054 unregisters all native subscriptions resolved before unmount", async () => {
    const view = render(<DockApp />);
    await act(async () => {});
    view.unmount();
    expect(unlisteners.length).toBeGreaterThan(5);
    for (const unlisten of unlisteners) expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("B054 unregisters subscriptions resolving after unmount", async () => {
    const registration = deferred<() => void>();
    const unlisten = vi.fn();
    ipc.listen.mockReturnValue(registration.promise);
    const view = render(<DockApp />);
    view.unmount();
    await act(async () => registration.resolve(unlisten));
    expect(unlisten).toHaveBeenCalledTimes(ipc.listen.mock.calls.length);
  });
});

describe("interaction regressions", () => {
  it.each([
    { text: "copy-only B", injected: false, copied: true },
    { text: "failed B", injected: false, error: "No focused target" },
  ])("B031/B050 disables Undo after inserted A is followed by $text", async (payload) => {
    window.history.replaceState(null, "", "/");
    render(<MainApp />);
    await act(async () => {});
    emit("transcript", { text: "inserted A", injected: true, copied: false });
    expect(screen.getByRole("button", { name: "Undo" })).toBeEnabled();
    emit("transcript", payload);
    // Once on the stage as it lands, once in Last result. A failure does not land.
    expect(screen.getAllByText(`“${payload.text}”`)).toHaveLength("error" in payload ? 1 : 2);
    expect(screen.getByRole("button", { name: "Undo" })).toBeDisabled();
    expect(screen.queryByText("INSERTED ✓")).not.toBeInTheDocument();
    expect(useStore.getState().lastResult).toMatchObject(payload);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(ipc.invoke).not.toHaveBeenCalledWith("undo_last_insert");
  });

  it("B031/B050 requires insertion confirmation before allowing Undo for a stop response", async () => {
    useStore.getState().setRecording(true);
    ipc.invoke.mockImplementation((command: string) => command === "stop_recording"
      ? Promise.resolve({ text: "unconfirmed result", duration_ms: 100 }) : defaultInvoke(command));
    render(<HomeTab />);
    fireEvent.click(screen.getAllByRole("button", { name: "Stop" })[0]);
    await act(async () => {});
    expect(screen.getAllByText("“unconfirmed result”")).toHaveLength(2);
    expect(screen.getByRole("button", { name: "Undo" })).toBeDisabled();
  });

  it("B029 saves the explicit shell target profile", async () => {
    render(<SettingsTab />);
    const target = screen.getByRole("radiogroup", { name: "Input target" });
    expect(within(target).getByRole("radio", { name: "Text fields" })).toHaveAttribute("aria-checked", "true");
    fireEvent.click(within(target).getByRole("radio", { name: "Shell (Bash, Zsh)" }));
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("set_settings", { settings: { input_target: "terminal" } }));
    expect(useStore.getState().settings).toMatchObject({ input_target: "terminal" });
    expect(screen.getByText(/custom or vi key maps may differ/)).toBeInTheDocument();
  });

  it("B025 reverts the polish provider when the backend rejects the change", async () => {
    ipc.invoke.mockImplementation((command: string) =>
      command === "set_settings" ? Promise.reject(new Error("backend refused")) : defaultInvoke(command));
    render(<SettingsTab />);
    const providers = screen.getByRole("radiogroup", { name: "Polish provider" });
    fireEvent.click(within(providers).getByRole("radio", { name: /Groq/i }));
    await waitFor(() => expect(useStore.getState().settings?.polish_provider).toBe("off"));
  });

  it("B029 keeps an unrelated setting when another one is changed", async () => {
    // Two handlers in flight at once must not overwrite each other: a whole
    // settings snapshot written back would revert the other change.
    const first = deferred<void>();
    let call = 0;
    ipc.invoke.mockImplementation((command: string) => {
      if (command !== "set_settings") return defaultInvoke(command);
      call += 1;
      return call === 1 ? first.promise : Promise.resolve();
    });
    render(<SettingsTab />);
    act(() => { void useStore.getState().patchSettings({ continuous: true }); });
    act(() => { useStore.getState().patchSettings({ audio_feedback: true }); });
    await act(async () => { first.resolve(); await Promise.resolve(); });
    expect(useStore.getState().settings).toMatchObject({ continuous: true, audio_feedback: true });
  });

  it("B049 clears the success flash when the next recording begins", () => {
    useStore.setState({ overlayState: { state: "inserted" } });
    render(<DockButton />);
    act(() => useStore.getState().setOverlayState({ state: "recording" }));
    expect(screen.getByRole("button", { name: "Stop recording" })).not.toHaveClass("ring-emerald-400");
  });

  it("B050 enables Undo for a new result even when its text is identical", async () => {
    useStore.setState({ lastResult: { text: "same text", duration_ms: 0, injected: true } });
    render(<HomeTab />);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Undone" })).toBeDisabled());
    act(() => useStore.setState({ lastResult: { text: "same text", duration_ms: 0, injected: true } }));
    expect(screen.getByRole("button", { name: "Undo" })).toBeEnabled();
  });

  it("B050 keeps Undo available after a refused native handoff", async () => {
    useStore.setState({ lastResult: { text: "text", duration_ms: 0, injected: true } });
    ipc.invoke.mockImplementation((command: string) => command === "undo_last_insert" ? Promise.reject("No external target") : defaultInvoke(command));
    render(<HomeTab />);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await act(async () => {});
    expect(screen.getByRole("button", { name: "Undo" })).toBeEnabled();
  });

  it("B051 derives Select all from visible IDs and preserves hidden selections", () => {
    useStore.setState({ history: [1, 2, 3].map((id) => ({ id, text: id === 1 ? "hidden" : "visible", created_at: "1", duration_ms: 0, source: "dictate" })) });
    render(<HistoryTab />);
    fireEvent.click(screen.getByRole("checkbox", { name: "Select dictation 1" }));
    fireEvent.change(screen.getByPlaceholderText(/Search/), { target: { value: "visible" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "Select dictation 2" }));
    expect(screen.getByRole("checkbox", { name: "Select all dictations" })).not.toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Select all dictations" })).toBePartiallyChecked();
    fireEvent.click(screen.getByRole("checkbox", { name: "Select all dictations" }));
    expect(screen.getByRole("checkbox", { name: "Select dictation 3" })).toBeChecked();
    fireEvent.change(screen.getByPlaceholderText(/Search/), { target: { value: "" } });
    expect(screen.getByRole("checkbox", { name: "Select dictation 1" })).toBeChecked();
  });

  describe("history beyond the newest page", () => {
    const entry = (id: number, text = `note ${id}`) => ({ id, text, created_at: "1", duration_ms: 0, source: "dictate" });
    const newestPage = Array.from({ length: 500 }, (_, i) => entry(1000 - i));

    it("rounds durations across the minute boundary", () => {
      useStore.setState({ history: [{ ...entry(1), duration_ms: 119900 }] });
      render(<HistoryTab />);
      expect(screen.getByText(/2m 0s/)).toBeInTheDocument();
    });

    it("loads older matches without mixing them into unfiltered history", async () => {
      useStore.setState({ history: [entry(1001, "recent")] });
      ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
        cmd === "search_history" ? Promise.resolve(args?.beforeId ? [entry(3, "old note")] : newestPage)
          : defaultInvoke(cmd, args));
      const { container } = render(<HistoryTab />);
      fireEvent.change(screen.getByPlaceholderText(/Search/), { target: { value: "note" } });
      await screen.findByText("note 1000");
      const scroll = (globalThis as unknown as { scrollListEnd: () => void }).scrollListEnd;
      act(() => { for (let i = 0; i < 9; i++) scroll(); });
      const more = Array.from(container.querySelectorAll("button")).find((b) => b.textContent === "Show older matches");
      expect(more).toBeDefined();
      await act(async () => { fireEvent.click(more!); });
      expect(ipc.invoke).toHaveBeenCalledWith("search_history", { query: "note", beforeId: 501 });
      act(() => scroll());
      expect(container.textContent).toContain("old note");
      fireEvent.change(screen.getByPlaceholderText(/Search/), { target: { value: "" } });
      expect(container.textContent).not.toContain("old note");
    }, 15000);

    it("stops pending playback when the recording is deleted", async () => {
      useStore.setState({ history: [{ ...entry(1), has_audio: true }] });
      const pending = deferred<ArrayBuffer>();
      ipc.invoke.mockImplementation((cmd: string) => cmd === "get_history_audio" ? pending.promise : defaultInvoke(cmd));
      render(<><HistoryTab /><ConfirmDialogHost /></>);
      fireEvent.click(screen.getByTitle("Play the recording"));
      fireEvent.click(screen.getByTitle("Delete"));
      await act(async () => {
        fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
      });
      const blob = vi.spyOn(window, "Blob");
      try {
        await act(async () => pending.resolve(new ArrayBuffer(10)));
        expect(blob).not.toHaveBeenCalled();
      } finally {
        blob.mockRestore();
      }
      expect(useToastStore.getState().items.map((t) => t.kind)).toEqual(["success"]);
    });

    it("keeps only the remaining selection after a partial bulk deletion", async () => {
      useStore.setState({ history: [entry(2), entry(1)] });
      ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === "delete_history" && args?.id === 1) return Promise.reject("failed to delete");
        if (cmd === "get_history") return Promise.resolve([entry(1)]);
        return defaultInvoke(cmd, args);
      });
      render(<><HistoryTab /><ConfirmDialogHost /></>);
      fireEvent.click(screen.getByLabelText("Select all dictations"));
      fireEvent.click(screen.getByText("Delete selected (2)"));
      await act(async () => {
        fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete (2)" }));
      });
      expect(screen.queryByText("note 2")).toBeNull();
      expect(screen.getByText("1 selected")).toBeInTheDocument();
    });

    it("searches the whole database, not only the loaded entries", async () => {
      useStore.setState({ history: newestPage });
      ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
        cmd === "search_history" ? Promise.resolve([entry(3, "Kubernetes rollout")]) : defaultInvoke(cmd, args));
      render(<HistoryTab />);
      fireEvent.change(screen.getByRole("textbox", { name: "Search all history" }), { target: { value: "kubernetes" } });
      expect(await screen.findByText("Kubernetes rollout")).toBeInTheDocument();
      expect(ipc.invoke).toHaveBeenCalledWith("search_history", { query: "kubernetes" });
    });

    it("loads older pages on request and stops at the end", async () => {
      useStore.setState({ history: newestPage });
      ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
        cmd === "get_history_before" ? Promise.resolve([entry(400, "an older note")]) : defaultInvoke(cmd, args));
      const { container } = render(<HistoryTab />);
      // Only the first rows are drawn; the rest appear as the list end scrolls into view.
      // Plain DOM queries keep this fast: role queries over 500 rows take a minute in jsdom.
      const rows = () => container.querySelectorAll("tbody tr").length;
      const scrollListEnd = (globalThis as unknown as { scrollListEnd: () => void }).scrollListEnd;
      expect(rows()).toBe(50);
      expect(screen.queryByText("Show older dictations")).not.toBeInTheDocument();
      act(() => scrollListEnd());
      expect(rows()).toBe(100);
      // Reaching the end in one render instead of eight keeps this test far
      // below the timeout on a loaded machine: drawing 500 rows step by step
      // re-renders nearly 3,000 of them.
      act(() => { for (let i = 0; i < 8; i++) scrollListEnd(); });
      expect(rows()).toBe(500);
      // Inside act, so the page has arrived and the list end is being watched
      // again before the next scroll. Waiting for the DOM alone can win that race.
      await act(async () => {
        fireEvent.click(screen.getByText("Show older dictations"));
      });
      expect(screen.queryByText("Loading…")).not.toBeInTheDocument();
      expect(ipc.invoke).toHaveBeenCalledWith("get_history_before", { beforeId: 501 });
      act(() => (globalThis as unknown as { scrollListEnd: () => void }).scrollListEnd());
      expect(screen.getByText("an older note")).toBeInTheDocument();
      expect(rows()).toBe(501);
      // A short page means the end of history: the button does not come back.
      expect(screen.queryByText("Show older dictations")).not.toBeInTheDocument();
      // Mounting 500 table rows in jsdom takes a second or two however it is
      // done; the margin is for a machine busy with other work.
    }, 15_000);

    it("hides Show older when everything fits on one page", () => {
      useStore.setState({ history: [entry(1)] });
      render(<HistoryTab />);
      expect(screen.queryByRole("button", { name: "Show older dictations" })).not.toBeInTheDocument();
    });
  });

  describe("sidebar", () => {
    it("groups the tabs, counts entries without changing link names, and folds with Ctrl+B", async () => {
      useStore.setState({
        dictionary: [{ id: 1, word: "OpenDictate", created_at: "1" }, { id: 2, word: "Waleed", created_at: "1" }],
        models: { ...status, stt_ready: true },
      });
      ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
        cmd === "get_dictionary" ? Promise.resolve(useStore.getState().dictionary)
          : cmd === "models_status" ? Promise.resolve({ ...status, stt_ready: true })
          : defaultInvoke(cmd, args));
      render(<MainApp />);
      await act(async () => {});
      const sidebar = screen.getByRole("complementary", { name: "Sidebar" });
      const words = within(sidebar).getByRole("group", { name: "Words" });
      expect(within(words).getByRole("button", { name: "Dictionary" })).toHaveTextContent("Dictionary2");
      expect(within(sidebar).getByRole("button", { name: /^Ready, .*Open Models$/ })).toBeInTheDocument();
      fireEvent.keyDown(window, { key: "b", ctrlKey: true });
      expect(within(sidebar).getByRole("button", { name: "Expand sidebar" })).toBeInTheDocument();
      expect(localStorage.getItem("od:sidebar")).toBe("collapsed");
      fireEvent.keyDown(window, { key: "b", ctrlKey: true });
      expect(localStorage.getItem("od:sidebar")).toBe("expanded");
    });
  });

  describe("delight", () => {
    it("marks each word milestone once and never for work done before the upgrade", () => {
      expect(nextMilestone(0, null)).toEqual({ show: null, store: 0 });
      expect(nextMilestone(12, 0)).toEqual({ show: 1, store: 1 });
      expect(nextMilestone(900, 1)).toEqual({ show: null, store: 1 });
      expect(nextMilestone(10_400, 1)).toEqual({ show: 10_000, store: 10_000 });
      expect(nextMilestone(10_400, 10_000)).toEqual({ show: null, store: 10_000 });
      // An upgrade with years of words sets the baseline silently.
      expect(nextMilestone(120_000, null)).toEqual({ show: null, store: 100_000 });
      // After a stats reset the baseline drops, so milestones can be earned again.
      expect(nextMilestone(30, 100_000)).toEqual({ show: null, store: 1 });
    });

    it("describes milestones and time saved in plain numbers", () => {
      expect(milestoneCopy(10_000)).toEqual({ title: "10,000 words by voice", body: "About 4 hours of typing at 40 words a minute." });
      expect(milestoneCopy(1_000).body).toBe("About 25 minutes of typing at 40 words a minute.");
      // 40 words: a minute to type, ten seconds to say.
      expect(secondsSaved("word ".repeat(40), 10_000)).toBe(50);
      expect(secondsSaved("hi there", 2_000)).toBeNull();
      expect(formatSpan(50)).toBe("50 seconds");
    });

    it("shows the milestone on Home once", async () => {
      localStorage.setItem("od:milestone-words", "1");
      useStore.setState({ stats: { daily: [], total_words: 1_050, total_sessions: 9, streak_days: 1, best_day: null, best_words: 0 } });
      const { unmount } = render(<HomeTab />);
      const note = await screen.findByRole("status", { name: "Milestone" });
      expect(note).toHaveTextContent("1,000 words by voice");
      fireEvent.click(within(note).getByRole("button", { name: "Dismiss" }));
      expect(screen.queryByRole("status", { name: "Milestone" })).not.toBeInTheDocument();
      unmount();
      render(<HomeTab />);
      await act(async () => {});
      expect(screen.queryByRole("status", { name: "Milestone" })).not.toBeInTheDocument();
      localStorage.removeItem("od:milestone-words");
    });

    it("says what landed on the stage and what it saved", () => {
      useStore.setState({ settings: { ...settings, voice_actions_enabled: true } });
      render(<HomeTab />);
      act(() => useStore.setState({ lastResult: { text: "word ".repeat(40).trim(), duration_ms: 10_000, injected: true } }));
      expect(screen.getByRole("heading", { name: "Inserted · 40 words" })).toBeInTheDocument();
      expect(screen.getByText("About 50 seconds quicker than typing it. Undo returns to the previous application, or say “scratch that”.")).toBeInTheDocument();
    });

    it("puts the real hotkey in the empty Last result", () => {
      render(<HomeTab />);
      expect(screen.getAllByLabelText("Global hotkey Ctrl+K")).toHaveLength(2);
    });
  });

  describe("learning from corrections", () => {
    it("suggests names and identifiers, not ordinary word fixes", () => {
      expect(wordsWorthLearning("open dictate is great", "OpenDictate is great", [])).toEqual(["OpenDictate"]);
      expect(wordsWorthLearning("I met while ed today", "I met Waleed today", [])).toEqual(["Waleed"]);
      expect(wordsWorthLearning("edit the file dot json", "edit the file.json and C++", [])).toEqual(["file.json", "C++"]);
      expect(wordsWorthLearning("put it over their", "put it over there", [])).toEqual([]);
      expect(wordsWorthLearning("hello. today", "hello. Today", [])).toEqual([]);
      expect(wordsWorthLearning("use plan light", "use PlanLite", ["planlite"])).toEqual([]);
      expect(wordsWorthLearning("so im here", "so I'm here", [])).toEqual([]);
    });

    it("offers the corrected words after an edit and adds the chosen ones", async () => {
      useStore.setState({ history: [{ id: 1, text: "ship open dictate to sam", created_at: "1", duration_ms: 0, source: "dictate" }] });
      render(<HistoryTab />);
      fireEvent.click(screen.getByTitle("Edit"));
      fireEvent.change(screen.getByRole("textbox", { name: "Edit dictation text" }), {
        target: { value: "ship OpenDictate to Sam" },
      });
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      const prompt = await screen.findByRole("region", { name: "Add corrected words to the Dictionary" });
      fireEvent.click(within(prompt).getByRole("button", { name: "Sam" }));
      expect(within(prompt).getByRole("button", { name: "Sam" })).toHaveAttribute("aria-pressed", "false");
      fireEvent.click(within(prompt).getByRole("button", { name: "Add 1 word" }));
      await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("add_dictionary_word", { word: "OpenDictate" }));
      expect(ipc.invoke).not.toHaveBeenCalledWith("add_dictionary_word", { word: "Sam" });
      await waitFor(() => expect(screen.queryByRole("region", { name: /Dictionary/ })).not.toBeInTheDocument());
    });

    it("does not ask when the edit only fixes ordinary words", async () => {
      useStore.setState({ history: [{ id: 1, text: "over their", created_at: "1", duration_ms: 0, source: "dictate" }] });
      render(<HistoryTab />);
      fireEvent.click(screen.getByTitle("Edit"));
      fireEvent.change(screen.getByRole("textbox", { name: "Edit dictation text" }), { target: { value: "over there" } });
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("update_history", { id: 1, text: "over there" }));
      expect(screen.queryByRole("region", { name: /Dictionary/ })).not.toBeInTheDocument();
    });
  });

  it("B052 sends Test Insert through native snippet expansion", async () => {
    useStore.setState({ snippets: [{ id: 1, trigger: "test", text: "{date}: {clipboard}", created_at: "1" }] });
    render(<SnippetsTab />);
    fireEvent.click(screen.getByTitle(/Insert into|Test Insert/));
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("test_snippet", { text: "{date}: {clipboard}" }));
  });

  it("copies a history entry through the system clipboard command", async () => {
    useStore.setState({ history: [{ id: 7, text: "copy this note", created_at: "1", duration_ms: 0, source: "hotkey" }] });
    render(<HistoryTab />);
    fireEvent.click(screen.getByTitle("Copy"));
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("copy_text", { text: "copy this note" }));
    expect(useToastStore.getState().items).toEqual([expect.objectContaining({ kind: "success", message: "Copied" })]);
  });

  it("B025 offers only polish providers that work", async () => {
    render(<SettingsTab />);
    const providers = screen.getByRole("radiogroup", { name: "Polish provider" });
    expect(within(providers).getByRole("radio", { name: "Local server" })).toBeEnabled();
    expect(within(providers).queryByRole("radio", { name: /Local SLM/ })).toBeNull();
  });
});

describe("company filtering and logos", () => {
  it("renders company filter buttons with SVG logos and filters models by company", () => {
    const models = [
      model("parakeet-tdt-ctc-110m-int8", { name: "Parakeet TDT 110M", company: "NVIDIA", streaming: false }),
      model("whisper-turbo-en", { name: "Whisper Turbo", company: "OpenAI", streaming: false }),
      model("omnilingual-asr-1600-languages-300m-ctc-int8", { name: "Omnilingual ASR 300M", company: "Meta", streaming: false }),
      model("cohere-transcribe-14-lang-int8", { name: "Cohere Transcribe 2B", company: "Cohere", streaming: false }),
    ];
    useStore.setState({ catalog: models, settings: { ...settings, stt_model: "parakeet-tdt-ctc-110m-int8" } });

    render(<ModelCard />);

    // All company filter pills should be present
    const toolbar = screen.getByRole("toolbar", { name: "Filter by company" });
    expect(within(toolbar).getByRole("button", { name: /^all$/i })).toBeInTheDocument();
    const nvidiaBtn = within(toolbar).getByRole("button", { name: /nvidia/i });
    const openaiBtn = within(toolbar).getByRole("button", { name: /openai/i });
    const metaBtn = within(toolbar).getByRole("button", { name: /meta/i });
    const cohereBtn = within(toolbar).getByRole("button", { name: /cohere/i });

    expect(nvidiaBtn).toBeInTheDocument();
    expect(openaiBtn).toBeInTheDocument();
    expect(metaBtn).toBeInTheDocument();
    expect(cohereBtn).toBeInTheDocument();

    // Verify company logos (svgs) are rendered within the company filter buttons
    expect(nvidiaBtn.querySelector("svg")).not.toBeNull();
    expect(openaiBtn.querySelector("svg")).not.toBeNull();
    expect(metaBtn.querySelector("svg")).not.toBeNull();
    expect(cohereBtn.querySelector("svg")).not.toBeNull();

    // Initially, all models in non-streaming view are visible
    expect(screen.getByText("Parakeet TDT 110M")).toBeInTheDocument();
    expect(screen.getByText("Whisper Turbo")).toBeInTheDocument();
    expect(screen.getByText("Omnilingual ASR 300M")).toBeInTheDocument();
    expect(screen.getByText("Cohere Transcribe 2B")).toBeInTheDocument();

    // Click Meta filter
    fireEvent.click(metaBtn);
    expect(screen.getByText("Omnilingual ASR 300M")).toBeInTheDocument();
    expect(screen.queryByText("Parakeet TDT 110M")).not.toBeInTheDocument();
    expect(screen.queryByText("Whisper Turbo")).not.toBeInTheDocument();
    expect(screen.queryByText("Cohere Transcribe 2B")).not.toBeInTheDocument();

    // Click All filter
    fireEvent.click(within(toolbar).getByRole("button", { name: /^all$/i }));
    expect(screen.getByText("Parakeet TDT 110M")).toBeInTheDocument();
    expect(screen.getByText("Omnilingual ASR 300M")).toBeInTheDocument();

    // Search query matches company name
    const searchInput = screen.getByPlaceholderText(/Filter models/);
    fireEvent.change(searchInput, { target: { value: "cohere" } });
    expect(screen.getByText("Cohere Transcribe 2B")).toBeInTheDocument();
    expect(screen.queryByText("Parakeet TDT 110M")).not.toBeInTheDocument();
    expect(screen.queryByText("Omnilingual ASR 300M")).not.toBeInTheDocument();
  });

  it("displays company badge on model cards", () => {
    const models = [
      model("omnilingual-asr-1600-languages-300m-ctc-int8", { name: "Omnilingual ASR 300M", company: "Meta", streaming: false }),
    ];
    useStore.setState({ catalog: models, settings: { ...settings, stt_model: "omnilingual-asr-1600-languages-300m-ctc-int8" } });

    render(<ModelCard />);
    // Badge on the card contains Meta
    const metaElements = screen.getAllByText("Meta");
    expect(metaElements.length).toBeGreaterThanOrEqual(2); // One in filter toolbar, one in model card badge
  });
});

describe("review 2026-12 regressions", () => {
  const dayKey = (d: Date) =>
    `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  const wordStats = (daily: { day: string; words: number }[]) => ({
    daily, total_words: daily.reduce((sum, d) => sum + d.words, 0), total_sessions: daily.length,
    streak_days: 1, best_day: null, best_words: 0,
  });

  describe("model cancellation", () => {
    it("reports a cancel as cancelled when model-cancelled arrives before ensure_model rejects", async () => {
      const install = deferred<void>();
      ipc.invoke.mockImplementation((command: string) =>
        command === "ensure_model" ? install.promise : defaultInvoke(command));
      render(<DockApp />);
      await act(async () => {});
      const download = useStore.getState().downloadModel("some-model");
      await act(async () => { await useStore.getState().cancelModel("some-model"); });
      // The backend announces the cancellation first...
      emit("model-cancelled", { file: "some-model" });
      // ...but the installation still owns its state until ensure_model settles.
      expect(useStore.getState().cancellingModels).toEqual(["some-model"]);
      expect(useStore.getState().modelDownloads).toEqual(["some-model"]);
      await act(async () => install.reject("model download cancelled"));
      await expect(download).resolves.toBe(false);
      expect(useStore.getState().modelDownloads).toEqual([]);
      expect(useStore.getState().cancellingModels).toEqual([]);
    });

    it("still finishes an installation this window did not start", async () => {
      render(<DockApp />);
      await act(async () => {});
      act(() => useStore.getState().addModelProgress({ file: "elsewhere", received: 5, total: 10 }));
      emit("model-cancelled", { file: "elsewhere" });
      expect(useStore.getState().modelProgress).toEqual([]);
    });
  });

  it("shares one update install between the popup and Settings, so a failure shows in both", async () => {
    let reject: (e: Error) => void = () => {};
    ipc.invoke.mockImplementation((cmd: string) => {
      if (cmd === "check_for_update") {
        return Promise.resolve({ current_version: "0.3.3", latest_version: "0.4.0", update_available: true, can_install: true });
      }
      if (cmd === "install_update") return new Promise((_, r) => (reject = r));
      return defaultInvoke(cmd);
    });
    render(<><UpdatePrompt /><UpdateSettings /></>);
    const popup = await screen.findByRole("complementary", { name: "Update available" });
    fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    await screen.findByRole("button", { name: "Download and install" });
    fireEvent.click(within(popup).getByRole("button", { name: "Update now" }));
    // Settings follows the install started in the popup instead of offering a second one.
    expect(screen.queryByRole("button", { name: "Download and install" })).not.toBeInTheDocument();
    expect(listeners.get("update-progress")?.size).toBe(1);
    emit("update-progress", { stage: "downloading", downloaded: 50, total: 100 });
    expect(screen.getAllByText("Downloading… 50%")).toHaveLength(2);
    await act(async () => reject(new Error("the download did not match its checksum")));
    expect(screen.getAllByRole("alert")).toHaveLength(2);
    // Neither is left without a way forward.
    expect(screen.getAllByRole("button", { name: "Download" })).toHaveLength(2);
    expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "install_update")).toHaveLength(1);
  });

  describe("global hotkey", () => {
    it("needs a modifier other than Shift, except for function keys", () => {
      expect(hotkeyRejection("shift+a")).toMatch(/Shift alone/);
      expect(hotkeyRejection("shift+space")).toMatch(/Shift alone/);
      expect(hotkeyRejection("a")).not.toBeNull();
      expect(hotkeyRejection("f5")).not.toBeNull();
      expect(hotkeyRejection("f13")).toBeNull();
      expect(hotkeyRejection("f24")).toBeNull();
      expect(hotkeyRejection("shift+f5")).toBeNull();
      expect(hotkeyRejection("ctrl+shift+a")).toBeNull();
      expect(hotkeyRejection("super+k")).toBeNull();
      expect(hotkeyRejection("alt+space")).toBeNull();
    });

    it("refuses Shift+A with a hint and accepts Shift+F5", async () => {
      render(<SettingsTab />);
      fireEvent.click(screen.getByRole("button", { name: "Capture" }));
      const input = await screen.findByLabelText("Press a key combination");
      await act(async () => {
        fireEvent.keyDown(input, { key: "A", code: "KeyA", shiftKey: true });
      });
      expect(screen.getByText(/Shift alone is not enough/)).toBeInTheDocument();
      expect(ipc.invoke).not.toHaveBeenCalledWith("set_settings", expect.anything());
      await act(async () => {
        fireEvent.keyDown(input, { key: "F5", code: "F5", shiftKey: true });
      });
      expect(ipc.invoke).toHaveBeenCalledWith("set_settings", { settings: { hotkey: "shift+f5" } });
    });
  });

  it("measures the microphone test on Home's scale, so normal speech is not 'too quiet'", async () => {
    render(<MicTest />);
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Start" })); });
    // About -30 dBFS: ordinary speech, which read as "Peak 3%" on the raw scale.
    act(() => useStore.setState({ level: 0.03 }));
    const shown = `Peak ${Math.round(meterValue(0.03) * 100)}%`;
    await waitFor(() => expect(screen.getByText(shown)).toBeInTheDocument());
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Stop" })); });
    expect(await screen.findByText("Mic working")).toBeInTheDocument();
  });

  it("applies history and audio changes without reloading the page, and batches stats", async () => {
    window.history.replaceState(null, "", "/");
    render(<MainApp />);
    await act(async () => {});
    ipc.invoke.mockClear();
    const entry = { id: 7, text: "dictation", created_at: "1", duration_ms: 1000, source: "hotkey" };
    emit("history-updated", { kind: "inserted", entry });
    emit("history-updated", { kind: "audio", id: 7 });
    emit("history-updated", { kind: "inserted", entry: { ...entry, id: 8 } });
    expect(useStore.getState().history).toEqual([{ ...entry, id: 8 }, { ...entry, has_audio: true }]);
    expect(ipc.invoke).not.toHaveBeenCalledWith("get_history");
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("word_stats"), { timeout: 2000 });
    expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "word_stats")).toHaveLength(1);
  });

  describe("refreshAll", () => {
    const entry = { id: 7, text: "deleted since", created_at: "1", duration_ms: 0, source: "dictate" };

    it("keeps a newly selected microphone when a slow device list arrives", async () => {
      const devices = deferred<unknown[]>();
      ipc.invoke.mockImplementation((cmd: string) => cmd === "list_mics" ? devices.promise : defaultInvoke(cmd));
      const refresh = useStore.getState().refreshAll();
      useStore.getState().setMic("usb");
      devices.resolve([{ id: "usb", label: "USB" }]);
      await refresh;
      expect(useStore.getState().mic).toBe("usb");
      expect(useStore.getState().mics).toEqual([{ id: "usb", label: "USB" }]);
    });

    it("retains known data when a refresh fails", async () => {
      const dictionary = [{ id: 1, word: "OpenDictate", created_at: "1" }];
      const snippets = [{ id: 2, trigger: "sig", text: "Regards", created_at: "1" }];
      useStore.setState({ dictionary, snippets });
      ipc.invoke.mockImplementation((cmd: string) =>
        ["get_dictionary", "list_snippets", "list_mics", "get_mic"].includes(cmd)
          ? Promise.reject("unavailable") : defaultInvoke(cmd));
      await useStore.getState().refreshAll();
      expect(useStore.getState()).toMatchObject({ dictionary, snippets, mic: "mic", mics: [{ id: "mic" }] });
    });

    it("never applies an older snapshot over a newer one", async () => {
      const slowHistory = deferred<unknown[]>();
      let calls = 0;
      ipc.invoke.mockImplementation((cmd: string) => {
        if (cmd !== "get_history") return defaultInvoke(cmd);
        calls += 1;
        return calls === 1 ? slowHistory.promise : Promise.resolve([]);
      });
      useStore.setState({ history: [entry] });
      const older = useStore.getState().refreshAll();
      const newer = useStore.getState().refreshAll();
      await act(async () => { await newer; });
      expect(useStore.getState().history).toEqual([]);
      await act(async () => { slowHistory.resolve([entry]); await older; });
      expect(useStore.getState().history).toEqual([]);
    });

    it("does not wait for a slow microphone list before applying the rest", async () => {
      const mics = deferred<unknown[]>();
      ipc.invoke.mockImplementation((cmd: string) => {
        if (cmd === "list_mics") return mics.promise;
        if (cmd === "get_dictionary") return Promise.resolve([{ id: 1, word: "Kubernetes", created_at: "1" }]);
        return defaultInvoke(cmd);
      });
      const refresh = useStore.getState().refreshAll();
      await waitFor(() => expect(useStore.getState().dictionary).toHaveLength(1));
      await act(async () => { mics.resolve([{ id: "usb", label: "USB mic" }]); await refresh; });
      expect(useStore.getState().mics).toEqual([{ id: "usb", label: "USB mic" }]);
    });
  });

  describe("debounced saves", () => {
    it("recolours the heatmap at once and saves only the colour the drag ends on", () => {
      vi.useFakeTimers();
      try {
        const { container } = render(<HeatmapTab />);
        const picker = container.querySelector<HTMLInputElement>('input[type="color"]')!;
        for (const hex of ["#111111", "#222222", "#333333"]) fireEvent.change(picker, { target: { value: hex } });
        expect(useStore.getState().settings?.heatmap_color).toBe("#333333");
        expect(ipc.invoke).not.toHaveBeenCalledWith("set_settings", expect.anything());
        act(() => { vi.advanceTimersByTime(300); });
        const saves = ipc.invoke.mock.calls.filter(([cmd]) => cmd === "set_settings");
        expect(saves).toEqual([["set_settings", { settings: { heatmap_color: "#333333" } }]]);
        // No full refresh for a colour.
        expect(ipc.invoke).not.toHaveBeenCalledWith("get_history");
      } finally {
        vi.useRealTimers();
      }
    });

    it("saves the Handsfree timeout once when the slider stops", () => {
      useStore.setState({ settings: { ...settings, handsfree_mode: true } });
      vi.useFakeTimers();
      try {
        const { container } = render(<SettingsTab />);
        const slider = container.querySelector<HTMLInputElement>("#timeout-slider")!;
        for (const value of ["10", "15", "20"]) fireEvent.change(slider, { target: { value } });
        expect(useStore.getState().settings?.handsfree_silence_timeout_sec).toBe(20);
        act(() => { vi.advanceTimersByTime(150); });
        const saves = ipc.invoke.mock.calls.filter(([cmd, args]) =>
          cmd === "set_settings" && "handsfree_silence_timeout_sec" in (args as { settings: object }).settings);
        expect(saves).toEqual([["set_settings", { settings: { handsfree_silence_timeout_sec: 20 } }]]);
      } finally {
        vi.useRealTimers();
      }
    });
  });

  it("drops the 'Inserted' message when an error follows it", () => {
    render(<HomeTab />);
    act(() => useStore.setState({ lastResult: { text: "hello world", duration_ms: 0, injected: true } }));
    expect(screen.getByText(/Inserted · 2 words/)).toBeInTheDocument();
    act(() => useStore.setState({ lastResult: { text: "", duration_ms: 0, error: "No focused target" } }));
    expect(screen.queryByText(/Inserted · 2 words/)).not.toBeInTheDocument();
  });

  describe("activity heatmap", () => {
    it("scales intensity to the user's own days but never below the old steps", () => {
      expect(activityThresholds([])).toEqual([2, 5, 10]);
      expect(activityThresholds([1, 2, 3, 0, 0])).toEqual([2, 5, 10]);
      const heavy = Array.from({ length: 100 }, (_, i) => (i + 1) * 20);
      expect(activityThresholds(heavy)).toEqual([500, 1000, 1500]);
    });

    it("labels every day for screen readers and moves between days with the arrow keys", () => {
      const today = new Date();
      const yesterday = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1);
      useStore.setState({ stats: wordStats([{ day: dayKey(today), words: 12 }, { day: dayKey(yesterday), words: 1 }]) });
      render(<HeatmapTab />);
      const todayCell = screen.getByRole("img", { name: /: 12 words$/ });
      // One tab stop for the grid, on today.
      expect(todayCell).toHaveAttribute("tabindex", "0");
      expect(screen.getByRole("img", { name: /: 1 word$/ })).toHaveAttribute("tabindex", "-1");
      act(() => todayCell.focus());
      fireEvent.keyDown(todayCell, { key: "ArrowUp" });
      const focused = document.activeElement as HTMLElement;
      expect(focused).toHaveAccessibleName(/: 1 word$/);
      expect(focused).toHaveAttribute("tabindex", "0");
      // The tooltip follows the keyboard, not only the mouse.
      expect(screen.getByText("1 word")).toBeInTheDocument();
    });

    it("moves 'today' forward at midnight while the tab stays open", () => {
      vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"] });
      try {
        vi.setSystemTime(new Date(2026, 0, 10, 23, 59, 0));
        useStore.setState({ stats: wordStats([]) });
        render(<HeatmapTab />);
        const last = () => { const cells = screen.getAllByRole("img"); return cells[cells.length - 1]; };
        expect(last()).toHaveAccessibleName(/Jan 10, 2026/);
        act(() => { vi.advanceTimersByTime(2 * 60 * 1000); });
        expect(last()).toHaveAccessibleName(/Jan 11, 2026/);
      } finally {
        vi.useRealTimers();
      }
    });
  });

  it("does not call the microphone ready when only the System default entry exists", () => {
    useStore.setState({ mics: [{ id: "default", label: "System default" }], mic: null });
    const { unmount } = render(<HomeTab />);
    expect(screen.getByText("Needs setup")).toBeInTheDocument();
    unmount();
    useStore.setState({ mics: [{ id: "default", label: "System default" }, { id: "usb", label: "USB mic" }] });
    render(<HomeTab />);
    expect(screen.queryByText("Needs setup")).not.toBeInTheDocument();
  });

  it("shows the real hotkey in the dock tooltip and follows changes made in another window", async () => {
    let hotkey = "ctrl+alt+space";
    ipc.invoke.mockImplementation((cmd: string) =>
      cmd === "get_settings" ? Promise.resolve({ ...settings, hotkey }) : defaultInvoke(cmd));
    render(<DockApp />);
    const button = screen.getByRole("button", { name: "Start recording" });
    await waitFor(() => expect(button).toHaveAttribute("title", "Start recording (Ctrl+Alt+Space)"));
    hotkey = "ctrl+shift+d";
    emit("settings-changed", {});
    await waitFor(() => expect(button).toHaveAttribute("title", "Start recording (Ctrl+Shift+D)"));
  });

  describe("execution provider", () => {
    it("shows the provider the engine runs on instead of the saved mode", () => {
      useStore.setState({ models: { ...status, gpu_mode: "auto", active_provider: "cpu" } });
      const { unmount } = render(<ModelsTab />);
      expect(screen.getByText("Runs on").nextElementSibling).toHaveTextContent("CPU");
      // "auto" fell back to the CPU: the saved mode is not shown.
      expect(screen.queryByText("GPU mode")).not.toBeInTheDocument();
      unmount();
      useStore.setState({ models: { ...status, gpu_mode: "auto", gpu_active: true, active_provider: "cuda" } });
      render(<ModelsTab />);
      expect(screen.getByText("Runs on").nextElementSibling).toHaveTextContent("CUDA");
    });

    it("falls back to the saved mode when the backend does not report a provider", () => {
      useStore.setState({ models: { ...status, gpu_mode: "auto", gpu_active: false } });
      render(<ModelsTab />);
      expect(screen.getByText("GPU mode").nextElementSibling).toHaveTextContent("Auto");
    });

    it("refreshes the model status when the backend reports a status change", async () => {
      window.history.replaceState(null, "", "/");
      render(<MainApp />);
      await act(async () => {});
      ipc.invoke.mockClear();
      emit("models-status-changed", {});
      await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("models_status"));
    });
  });
});

describe("cancel, clipboard and local polish", () => {
  it("shows recording time with captions, then reports a recovered transcript", () => {
    useStore.setState({ recording: true, partial: "A live caption" });
    render(<DockButton />);
    expect(screen.getByText("Rec")).toBeInTheDocument();
    expect(screen.getByText("A live caption")).toBeInTheDocument();
    expect(screen.getByLabelText("Elapsed 00:00")).toBeInTheDocument();
    act(() => useStore.getState().setOverlayState({ state: "transcribing" }));
    expect(screen.getByRole("status")).toHaveTextContent("Transcribing");
    act(() => {
      useStore.getState().setRecording(false);
      useStore.getState().setOverlayState({ state: "error", message: "The recovered text is in History." });
    });
    expect(screen.getByRole("status")).toHaveTextContent("Saved to History");
  });

  it("cancels from the dock while recording", async () => {
    useStore.setState({ recording: true, partial: "recording…" });
    render(<DockButton />);
    fireEvent.click(screen.getByRole("button", { name: "Cancel dictation" }));
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("cancel_recording"));
    expect(ipc.invoke).not.toHaveBeenCalledWith("stop_recording");
  });

  it("offers no cancel button while idle", () => {
    render(<DockButton />);
    expect(screen.queryByRole("button", { name: "Cancel dictation" })).toBeNull();
  });

  it("warns only when the polish server is another machine", () => {
    useStore.setState({
      settings: { ...settings, polish_provider: "local_server", local_polish_url: "http://localhost:11434/v1" },
    });
    render(<SettingsTab />);
    expect(screen.queryByText(/not on this computer/)).toBeNull();
    fireEvent.change(screen.getByLabelText("Server address"), { target: { value: "http://10.0.0.5:11434/v1" } });
    expect(screen.getByText(/not on this computer/)).toBeTruthy();
  });

  it("saves the clipboard preference", async () => {
    render(<SettingsTab />);
    fireEvent.click(screen.getByRole("switch", { name: "Keep my clipboard" }));
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("set_settings", { settings: { restore_clipboard: false } }));
  });
});

describe("dock dragging", () => {
  const rect = (left: number, width: number, height: number): DOMRect => ({
    left, top: 0, width, height, right: left + width, bottom: height,
    x: left, y: 0, toJSON: () => ({}),
  });

  it("drags the dock from a preset and shifts the window when promoting to custom", async () => {
    useStore.setState({ settings: { ...settings, dock_position: "bottom_right" } });
    render(<DockButton />);
    const grip = screen.getByTitle("Drag dock");
    const strip = grip.closest("[data-dock-drag]") as HTMLElement;
    const container = strip.parentElement as HTMLElement;
    // bottom_right puts a 100 px strip at the right edge of the 210 px window.
    container.getBoundingClientRect = () => rect(0, 210, 29);
    strip.getBoundingClientRect = () => rect(106, 100, 25);
    const pointer = { pointerId: 1, pointerType: "mouse", isPrimary: true, button: 0 };
    fireEvent.pointerDown(grip, { ...pointer, clientX: 10, clientY: 12, screenX: 500, screenY: 700 });
    fireEvent.pointerMove(container, { ...pointer, clientX: -40, clientY: -48, screenX: 450, screenY: 640 });
    fireEvent.pointerUp(container, { ...pointer, clientX: -40, clientY: -48, screenX: 450, screenY: 640 });
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("finish_dock_drag", { shift: 51 }));
    expect(ipc.invoke).toHaveBeenCalledWith("move_dock", { grab: [10, 12], touch: null });
  });

  it("drags a custom dock with touch coordinates and finishes without a shift", async () => {
    useStore.setState({ settings: { ...settings, dock_position: "custom" } });
    render(<DockButton />);
    const grip = screen.getByTitle("Drag dock");
    const strip = grip.closest("[data-dock-drag]") as HTMLElement;
    const container = strip.parentElement as HTMLElement;
    const pointer = { pointerId: 2, pointerType: "touch", isPrimary: true, button: 0 };
    fireEvent.pointerDown(grip, { ...pointer, clientX: 20, clientY: 14, screenX: 300, screenY: 400 });
    fireEvent.pointerMove(container, { ...pointer, clientX: 60, clientY: -31, screenX: 340, screenY: 355 });
    fireEvent.pointerUp(container, { ...pointer, clientX: 70, clientY: -41, screenX: 350, screenY: 345 });
    await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("finish_dock_drag", { shift: 0 }));
    const moves = ipc.invoke.mock.calls.filter(([command]) => command === "move_dock");
    expect(moves[0]).toEqual(["move_dock", { grab: [20, 14], touch: [340, 355] }]);
    expect(moves[moves.length - 1]).toEqual(["move_dock", { grab: [20, 14], touch: [350, 345] }]);
  });

  it("does not start a drag from a control button or a tap without movement", () => {
    render(<DockButton />);
    const grip = screen.getByTitle("Drag dock");
    const strip = grip.closest("[data-dock-drag]") as HTMLElement;
    const container = strip.parentElement as HTMLElement;
    const pointer = { pointerId: 3, pointerType: "mouse", isPrimary: true, button: 0 };
    const start = screen.getByRole("button", { name: "Start recording" });
    fireEvent.pointerDown(start, { ...pointer, clientX: 20, clientY: 14, screenX: 300, screenY: 400 });
    fireEvent.pointerMove(container, { ...pointer, clientX: 60, clientY: 60, screenX: 340, screenY: 446 });
    fireEvent.pointerUp(container, { ...pointer, clientX: 60, clientY: 60, screenX: 340, screenY: 446 });
    fireEvent.pointerDown(grip, { ...pointer, clientX: 20, clientY: 14, screenX: 300, screenY: 400 });
    fireEvent.pointerUp(grip, { ...pointer, clientX: 21, clientY: 15, screenX: 301, screenY: 401 });
    const moves = ipc.invoke.mock.calls.filter(([command]) =>
      command === "move_dock" || command === "finish_dock_drag");
    expect(moves).toEqual([]);
  });
});

describe("built-in AI polish", () => {
  const polishModels = [
    model("qwen3.5-0.8b", { name: "Qwen3.5 0.8B", kind: "llm", engine_key: null, company: "Qwen", installed: true }),
    model("qwen3.5-2b", { name: "Qwen3.5 2B", kind: "llm", engine_key: null, company: "Qwen" }),
  ];

  it("lists polish models apart from speech models and selects one for polish", async () => {
    useStore.setState({ catalog: [model("parakeet-tdt-ctc-110m-int8", { name: "Parakeet TDT 110M" }), ...polishModels] });
    render(<ModelCard />);
    expect(screen.getByText("AI polish models")).toBeInTheDocument();
    expect(screen.getByText("Qwen3.5 2B")).toBeInTheDocument();
    // Only the downloaded model can be used.
    fireEvent.click(screen.getByRole("button", { name: "Use for polish" }));
    await waitFor(() =>
      expect(ipc.invoke).toHaveBeenCalledWith("set_settings", {
        settings: { polish_provider: "built_in", builtin_polish_model: "qwen3.5-0.8b" },
      }),
    );
  });

  it("asks for a download when the chosen model is missing", () => {
    useStore.setState({
      catalog: polishModels,
      settings: { ...settings, polish_provider: "built_in", builtin_polish_model: "qwen3.5-2b" },
    });
    render(<SettingsTab />);
    expect(screen.getByText(/Download Qwen3.5 2B in the/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Test" })).toBeDisabled();
  });
});

describe("modes, editing by voice and kept recordings", () => {
  const preset: Mode = {
    id: "chat", name: "Chat", enabled: false, apps: ["slack", "discord"], style: "custom",
    prompt: "Write a short chat message.", use_clipboard: false, press_enter: false,
  };

  it("reads app lists typed with commas", () => {
    expect(parseApps(" slack, Discord ,, slack ,discord")).toEqual(["slack", "Discord"]);
    expect(parseApps("")).toEqual([]);
  });

  it("turns a mode on and saves every mode", async () => {
    useStore.setState({ settings: { ...settings, polish_provider: "built_in", modes: [preset] } });
    render(<ModesSettings />);
    fireEvent.click(screen.getByRole("switch", { name: "Use the Chat mode" }));
    await waitFor(() =>
      expect(ipc.invoke).toHaveBeenCalledWith("set_settings", {
        settings: { modes: [{ ...preset, enabled: true }] },
      }),
    );
    expect(useStore.getState().settings?.modes?.[0].enabled).toBe(true);
  });

  it("adds a mode with its own instructions and apps", async () => {
    useStore.setState({ settings: { ...settings, polish_provider: "built_in", modes: [] } });
    render(<ModesSettings />);
    fireEvent.click(screen.getByRole("button", { name: "Add a mode" }));
    const save = screen.getByRole("button", { name: "Save" });
    // A custom mode needs instructions.
    expect(save).toBeDisabled();
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Support" } });
    fireEvent.change(screen.getByLabelText("Apps"), { target: { value: "zendesk, freshdesk" } });
    fireEvent.change(screen.getByLabelText("Instructions"), { target: { value: "Reply politely." } });
    fireEvent.click(save);
    await waitFor(() => {
      const call = ipc.invoke.mock.calls.find(([cmd]) => cmd === "set_settings");
      const modes = (call?.[1] as { settings: { modes: Mode[] } }).settings.modes;
      expect(modes).toHaveLength(1);
      expect(modes[0]).toMatchObject({
        name: "Support", apps: ["zendesk", "freshdesk"], prompt: "Reply politely.",
        style: "custom", enabled: true,
      });
    });
  });

  it("restores the saved modes when the backend refuses them", async () => {
    useStore.setState({ settings: { ...settings, polish_provider: "built_in", modes: [preset] } });
    ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
      cmd === "set_settings"
        ? Promise.reject("every mode needs a name")
        : cmd === "get_settings"
          ? Promise.resolve({ ...settings, modes: [preset] })
          : defaultInvoke(cmd, args));
    render(<ModesSettings />);
    fireEvent.click(screen.getByRole("switch", { name: "Use the Chat mode" }));
    await waitFor(() => expect(useStore.getState().settings?.modes?.[0].enabled).toBe(false));
  });

  it("offers editing by voice only with AI voice polish on", () => {
    useStore.setState({ settings: { ...settings, polish_provider: "off", modes: [] } });
    const { unmount } = render(<ModesSettings />);
    expect(screen.getByRole("switch", { name: "Edit selected text by voice" })).toBeDisabled();
    expect(screen.getByText(/Turn on AI voice polish above/)).toBeInTheDocument();
    unmount();
    useStore.setState({ settings: { ...settings, polish_provider: "groq", modes: [] } });
    render(<ModesSettings />);
    fireEvent.click(screen.getByRole("switch", { name: "Edit selected text by voice" }));
    expect(ipc.invoke).toHaveBeenCalledWith("set_settings", { settings: { edit_by_voice: true } });
  });

  it("shows the app the last dictation went into", async () => {
    ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
      cmd === "last_active_app"
        ? Promise.resolve({ name: "Slack", title: "general" })
        : defaultInvoke(cmd, args));
    useStore.setState({ settings: { ...settings, modes: [] } });
    render(<ModesSettings />);
    expect(await screen.findByText("Slack")).toBeInTheDocument();
  });

  it("transcribes a kept recording again with another model", async () => {
    useStore.setState({
      catalog: [
        model("parakeet-tdt-ctc-110m-int8", { installed: true, name: "Parakeet 110M" }),
        model("whisper-base", { installed: true, name: "Whisper Base" }),
        model("streaming-one", { installed: true, streaming: true, name: "Live model" }),
      ],
      history: [
        { id: 4, text: "old text", created_at: "1", duration_ms: 900, source: "hotkey", has_audio: true },
        { id: 5, text: "no audio", created_at: "1", duration_ms: 900, source: "hotkey" },
      ],
    });
    ipc.invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
      cmd === "reprocess_history" ? Promise.resolve("new text") : defaultInvoke(cmd, args));
    render(<HistoryTab />);
    // Only the entry with a recording offers it.
    expect(screen.getAllByTitle("Transcribe again")).toHaveLength(1);
    expect(screen.getAllByTitle("Play the recording")).toHaveLength(1);
    fireEvent.click(screen.getByTitle("Transcribe again"));
    fireEvent.click(await screen.findByRole("combobox", { name: "Model" }));
    expect(screen.queryByRole("option", { name: "Live model" })).toBeNull();
    expect(screen.queryByRole("option", { name: "Parakeet 110M" })).toBeNull();
    const whisper = await screen.findByRole("option", { name: "Whisper Base" });
    fireEvent.pointerDown(whisper, { pointerType: "mouse" });
    fireEvent.click(whisper);
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: "Model" })).toHaveTextContent("Whisper Base"),
    );
    fireEvent.click(screen.getByRole("button", { name: "Transcribe" }));
    await waitFor(() =>
      expect(ipc.invoke).toHaveBeenCalledWith("reprocess_history", { id: 4, modelId: "whisper-base" }),
    );
  });

  it("explains the new settings rows", () => {
    render(<SettingsTab />);
    expect(screen.getByRole("switch", { name: "Pause media while dictating" })).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Keep recordings" })).toBeInTheDocument();
    expect(screen.getByText(/A quick tap starts a recording/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("switch", { name: "Keep recordings" }));
    expect(ipc.invoke).toHaveBeenCalledWith("set_settings", { settings: { keep_audio: true } });
  });
});
