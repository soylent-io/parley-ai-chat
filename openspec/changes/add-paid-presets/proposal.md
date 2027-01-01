# Proposal

## Why

The first release ships only free-tier providers (change 5). Users with paid accounts want the OpenAI, DeepSeek and Qwen (Alibaba Model Studio) APIs directly. All three speak OpenAI Chat Completions through genai, but each has quirks: OpenAI's reasoning models take other parameters, DeepSeek has managed thinking and a balance error, Qwen has regions with region-bound keys and its own thinking switch.

## What Changes

- Three presets added to the preset table of `add-provider-framework` (see `openspec/references/architecture.md`): OpenAI (`AdapterKind::from_model` → `OpenAI` or `OpenAIResp`), DeepSeek (`DeepSeek`), Qwen (`QwenCloud` International or `Aliyun` China, region picker).
- Reasoning per preset: OpenAI `reasoning_effort`; DeepSeek `thinking` + `reasoning_effort` (genai managed thinking), clamped to its levels; Qwen `enable_thinking` via `extra_body`.
- The effort-suffix escape hatch from change 5 covers ids such as `qwen3-max`.
- Error additions: OpenAI `insufficient_quota` (429) and DeepSeek "Insufficient Balance" (402) as balance quota errors.
- Models: OpenAI list with non-chat ids filtered; DeepSeek and Qwen lists; capability rows (reasoning levels, temperature, images, PDFs) in the static table.
- Settings → Providers: the three presets with "Get a key" links, Qwen region, and a "Paid API" line in place of a free-options hint.
- Tool calls for the three presets, on top of change 17: capability rows and the reasoning DeepSeek and Qwen need back.
- wiremock fixtures per preset and `#[ignore]` contract tests.

## Capabilities

### New Capabilities
- `paid-presets`: the OpenAI, DeepSeek and Qwen presets: endpoint setup, request mapping, reasoning, errors and models.

### Modified Capabilities
<!-- none -->

## Impact

- `crates/parley-providers`: preset rows, `quirks::{openai, deepseek, qwen}`, capability rows, fixtures under `tests/fixtures/{openai,deepseek,qwen}/`.
- `parley-core`: `Endpoint.qwen_region`.
- `parley-app`: Qwen region picker in `src/ui/settings/providers.rs`.
- No new dependencies. Contract tests use `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`, `DASHSCOPE_API_KEY`.
- Depends on changes 5 and 17. Change 9's attachment capability table gains the rows in design.md.
