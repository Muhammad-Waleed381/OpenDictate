# GPU acceleration

OpenDictate ships in two builds:

- **Standard build** (every platform): the sherpa-onnx models run on the CPU.
  It links the static CPU build of sherpa-onnx, which cannot use a GPU. The
  GGUF models (Cohere Transcribe 2, 2 Nano and Parakeet TDT 0.6B v3, run by
  transcribe.cpp) use the GPU: Metal on macOS, Vulkan on Linux and Windows. See
  [Vulkan](#vulkan-the-gguf-models) below.
- **CUDA build** (Linux `.deb`): links the CUDA 12 / cuDNN 9 build of
  sherpa-onnx, so models can run on an NVIDIA GPU. The release asset ends in
  `_amd64-cuda.deb`. There is no Windows CUDA build for now: sherpa-onnx
  2.0.2 and later publish no Windows CUDA archive. The Windows path in
  `.github/actions/cuda-libs` and `scripts/inject-windows-libs.py` is kept so
  it can be restored by adding the archive to `.github/checksums.txt` and a
  `windows-latest` CUDA entry to the release matrix.

The CUDA build bundles sherpa-onnx and ONNX Runtime with its CUDA provider.
The machine still needs the NVIDIA driver, the CUDA 12 runtime and cuDNN 9
installed; without them it falls back to the CPU. It also has the Vulkan
support of the standard build for the GGUF models.

There is no macOS GPU build. CoreML measured no speed-up (see below), and
Apple Silicon CPUs are already fast with these models. Cohere Transcribe 2
uses Metal there, as before.

## How it works

- **Settings → GPU acceleration** (`settings.gpu`), shown in the CUDA build
  and in the Linux and Windows standard builds:
  - `auto` *(default for new installs in those builds)*: CUDA when an NVIDIA
    GPU is found; the GGUF models use a discrete Vulkan GPU when there is
    one, and the CPU on integrated graphics (see below)
  - `cuda` (CUDA build): explicit request
  - `vulkan`: the GGUF models on a Vulkan GPU, integrated graphics
    included, the other models on the CPU
  - `off`: CPU only
- A build without GPU support shows a link to the CUDA download instead of
  the setting (on Linux; Windows and macOS show nothing). Existing installs
  keep their saved setting, which was `off` in the standard build, so they
  turn it on in Settings.
- Engine construction **always falls back to CPU** when a GPU provider cannot
  be created (no drivers, missing libraries, unsupported model).
- The Models page shows the provider the loaded engine actually runs on
  (`Running on: CUDA`, `Vulkan` or `CPU`, from `active_provider` in the models status,
  refreshed after each dictation), so `auto` falling back to the CPU is
  visible. The model list adds a `GPU: <provider>` chip while it runs off-CPU.
- Changing the setting drops cached engines, so it applies from the next
  dictation, with no restart. The live-caption zipformer stays on CPU.
- The in-app updater keeps each build on its own kind: the CUDA build only
  installs `-cuda` assets, and the standard build never does.

## Vulkan (the GGUF models)

The Linux and Windows release builds are made with `--features vulkan`. It
builds transcribe.cpp as shared libraries whose compute backends are modules
loaded at runtime: one CPU module per processor generation, and a Vulkan
module. The executable itself does not link the Vulkan loader, so the app
starts on machines without a Vulkan driver (VMs, CI runners, Windows without
`vulkan-1.dll`, Linux without `libvulkan.so.1`). There the Vulkan module
fails to load and is skipped, and the models run on the CPU.

With `gpu` on `vulkan`, loading a GGUF model takes a discrete GPU first,
then an integrated one, then the CPU. `auto` (and `cuda`) take a discrete GPU
or the CPU, never integrated graphics: on an i5-8350U laptop its UHD 620 was
no faster than the processor (LibriSpeech, 8 minutes, real-time factor):

| Model | CPU | UHD 620 |
| :--- | :---: | :---: |
| Cohere Transcribe 2 Nano | 0.24 | 0.24 |
| Parakeet TDT 0.6B v3 | 0.15 | 0.26 |
| Whisper Large v3 Turbo | 3.2 | slower still |

On the GPU it transcribes one second of silence before it reports ready:
this compiles the GPU pipelines and catches a driver that cannot run the
model, which falls back to the CPU. The first load after installing compiles
the shaders, which took 40 seconds on that laptop; the driver caches them,
so later loads took two seconds. `off`
loads the model on the CPU. To keep the Vulkan driver from loading at all,
start the app with `TRANSCRIBE_BACKENDS=cpu`.

Packaging (`src-tauri/build.rs`): the build copies the libraries and modules
from transcribe.cpp's install folder to `src-tauri/gguf-runtime/`, which
`bundle.resources` installs. On Windows they land next to the executable,
where Windows finds them. On Linux they go to the resource directory,
`/usr/lib/OpenDictate`, which the executable's RUNPATH names; the AppImage has
the same tree. The app also tells the engine where its resources are, in case
a packaging tool moved the library away from the modules. A build without the
feature leaves the folder empty and installs nothing.

Building it needs the Vulkan headers, `glslc` and SPIRV-Headers; the LunarG
Vulkan SDK has all three. CI installs it with `.github/actions/vulkan-sdk`,
checked against `.github/checksums.txt` and cached. Locally:

```bash
export VULKAN_SDK=/path/to/vulkansdk/x86_64   # Windows: C:\VulkanSDK\<version>
export PATH="$VULKAN_SDK/bin:$PATH"
cargo test --workspace --lib --features opendictate/vulkan
npm run tauri -- build --features vulkan
```

The modules make the installers bigger: about 42 MB for the Vulkan module
(its shaders are compiled in) and 20 MB for the CPU modules, before
compression. Windows uses the static C runtime here too (see
`.cargo/config.toml`), so each DLL carries its own copy; they only share
memory through transcribe.cpp's and ggml's C interfaces.

## How the CUDA build is made

The Release workflow builds it on every `v*` tag, next to the standard
installers. `.github/actions/cuda-libs` downloads the sherpa-onnx CUDA archive
that matches the `sherpa-onnx-sys` version in `Cargo.lock`, checks it against
the SHA-256 listed in `.github/checksums.txt` (an archive that is not listed
there is refused, so add the new archives there when upgrading sherpa-onnx),
points
`SHERPA_ONNX_LIB_DIR` at it, and adds the runtime libraries to the installer:

- Linux: `scripts/inject-linux-libs.py` adds the `.so` files to the `.deb`
  under `/usr/lib/opendictate`, and `src-tauri/build.rs` gives the binary a
  matching RUNPATH (from `OPENDICTATE_LINUX_RPATH`).
- Windows: `scripts/inject-windows-libs.py` adds the DLLs to
  `bundle.resources`, which installs them next to the executable.

The TensorRT provider and the C++ API libraries are left out, since the app
never loads them. To check the packaging without publishing, run the
**CUDA build (dry run)** workflow (`gpu-build.yml`) on a branch; it attaches
the installer to the run.

Locally on Linux, with the CUDA archive extracted:

```bash
export SHERPA_ONNX_LIB_DIR=/path/to/extracted/lib
export OPENDICTATE_LINUX_RPATH=/usr/lib/opendictate
python3 scripts/inject-linux-libs.py
npm run tauri -- build --bundles deb --features gpu-shared -- --no-default-features
```

The inject scripts edit `src-tauri/tauri.conf.json`; don't commit that change.
Keep the CPU and shared features mutually exclusive: `--no-default-features`
is passed to Cargo to turn off the default `cpu-static` feature.

## Status / verification matrix

| Path | Code | Fallback tested | Acceleration measured |
|---|---|---|---|
| CPU | ✅ | — | ✅ (RTF benchmark) |
| CUDA | ✅ | ✅ **live** — gpu-linked build on a GPU-less machine resolves to CPU and loads the real model (`cuda_request_falls_back_to_cpu_without_gpu`) | ⏳ pending hardware run |
| Vulkan (GGUF) | ✅ | ✅ the CPU is used when no device or module loads; the CI runners have no GPU | ✅ Intel UHD 620 (see below) |
| CoreML | ✅ plumbing only | ✅ hardware gate forces CPU off-macOS, and the link-mode gate forces CPU on `cpu-static` builds | ❌ **measured: no acceleration** (see below) |

### Vulkan measurement, Intel UHD 620, Linux, `vulkan` build

Cohere Transcribe 2 Nano (Q4_K_M), 38.4 s of speech, `smoke file` on an
Intel Core i5-8350U laptop with Mesa 25.2. The machine was busy with other
work during the runs, so the CPU times varied a lot between runs.

| Requested | Reported | Load | Run | RTF |
|---|---|---|---|---|
| `off` | cpu | 0.3–0.6 s | 41–96 s | 1.06–2.49 |
| `auto` | vulkan | 1.8–2.2 s (40 s the first time) | 18–21 s | 0.47–0.54 |

Both gave the same transcript.

### CoreML measurement, Apple M4 (10-core), macOS 26.5, `cpu-static` build

Parakeet TDT 110M int8, identical 30s of speech, best of 8 runs:

| Requested | Reported | Best | RTF | vs realtime |
|---|---|---|---|---|
| `cpu` | cpu | 0.527s | 0.0176 | 56.9x |
| `coreml` | coreml | 0.500s | 0.0167 | 60.0x |

The 5% gap is run-to-run noise, not acceleration — both ran on CPU.
sherpa-onnx says so itself on the CoreML attempt:

```
session.cc:GetSessionOptionsImpl:354
CoreML is for Apple only since onnxruntime>=1.15. Fallback to cpu!
```

The default `cpu-static` link has no execution providers compiled in, so the
CoreML request is discarded internally. Note the engine still **reported**
`coreml` before the link-mode gate was added — that is the false-positive
`GPU ✓` chip this gate exists to prevent.

Hardware gating: providers are only *requested* when the machine plausibly
has them (NVIDIA driver probe for CUDA), so reported providers are truthful.
sherpa-onnx additionally degrades gracefully internally as a second net.

When acceleration gets its first real measurement, record the RTF here.
