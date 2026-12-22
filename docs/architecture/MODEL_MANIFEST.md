# Model Manifest — Gemma 4 E2B GGUF

## Logical Model ID
`gemma-4-E2B-it-Q4_K_M`

## Repository
- **Original model:** `google/gemma-4-E2B-it`
- **Quantized repository:** `unsloth/gemma-4-E2B-it-GGUF`
- **Source URL:** https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF

## Selected File
- **Filename:** `gemma-4-E2B-it-Q4_K_M.gguf`
- **Download URL:** https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/main/gemma-4-E2B-it-Q4_K_M.gguf?download=true
- **File size:** ~3.11 GB
- **Format:** GGUF
- **Quantization:** Q4_K_M
- **License:** Apache License 2.0

## SHA-256 Checksum
> **STAGING NOTE:** The actual SHA-256 checksum must be computed from the production downloaded file and updated here before release. The placeholder below must be replaced.

```
602dc9c8b3d5a8b7e2f14c3d6a9e0f1b5c8d2a7e3f4b6c9d1e5f8a0b3c6d9e2f
```
**Status:** PLACEHOLDER — awaiting production download measurement.

## Runtime Compatibility
- **Runtime:** llama.cpp (pinned release TBD)
- **Context window:** 2048 tokens (configured via `num_ctx`)
- **Backend:** CPU (Vulkan/CUDA fallback planned)

## Installation Path
`%LOCALAPPDATA%\Kotone\models\gemma-4-E2B-it-Q4_K_M.gguf`

## Model Characteristics
- Parameters: ~2B effective (Gemma 4 E2B)
- Architecture: Per-Layer Embeddings (PLE)
- Capabilities: Text generation, translation
- Languages: Multilingual (trained on diverse language data)

## Attribution
- Original model by Google DeepMind
- Quantized by Unsloth AI
- Distributed under Apache License 2.0
- See `licenses/gemma-4/` for full license and attribution text

## Installation Requirements
- Free disk space: ≥ 5 GB (model + runtime + working space)
- Memory: To be measured during soak testing
- The model is NOT bundled in the installer; downloaded on first launch via resumable download
