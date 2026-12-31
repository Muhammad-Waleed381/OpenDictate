// TelegramMessenger/TinyASR, pinned compressed assets (bytes and SHA-256).
macro_rules! tiny_url {
    ($file:expr) => { concat!("https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/", $file, ".gz") };
}

const TINY_HELPERS: &[(&str, &str, u64, &str)] = &[
    ("silero_vad.onnx", tiny_url!("silero_vad.onnx"), 1936861, "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13"),
    ("tinylid.bin", tiny_url!("tinylid.bin"), 3877996, "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876"),
];

const TINY_MODELS: &[ModelDef] = &[
    ModelDef {
        id: "tinyasr-en-ru-uk",
        name: "TinyASR (en/ru/uk)",
        kind: "stt",
        engine_key: Some("tinyasr"),
        company: Some("Telegram"),
        size_bytes: 33400935,
        url: tiny_url!("en-ru-uk.tzf"),
        sha256: Some("5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53"),
        available: true,
        streaming: false,
        family: Family::TinyAsr,
        languages: Languages { codes: &["en", "ru", "uk"], auto: true, forced: true },
        replaced_archives: false,
    },
];
