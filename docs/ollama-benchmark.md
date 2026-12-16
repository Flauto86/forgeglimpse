# Comparing local models

For this beta, keep `qwen2.5-coder:7b` as the smallest tested model that handled the key evidence in all three examples. It can still give weak advice or make unsupported assumptions. Treat results as leads for manual verification. This small screen cannot establish general quality equivalence.

## Reproduce

Use Python 3.10 or later at the repository root. Install the candidate models in a local Ollama instance beforehand. Run the following command with the desired model names. The script uses only synthetic observations and writes JSON Lines to standard output. It never connects to the application database, changes settings or downloads models.

```sh
python tools/bench_ollama.py --threads 6 qwen3:0.6b qwen2.5-coder:7b qwen3:1.7b qwen3:4b
```

The default loopback port is 11434. Use `--port` for a separate instance. The [script](../tools/bench_ollama.py) reads both objectives and the system prompt from the Rust source. Each model receives two [chat requests](https://docs.ollama.com/api/chat) per example with thinking off, temperature 0, a 4096-token context, a 560-token output limit and the four required fields. Check each answer for usable Russian, evidence, meaningful next steps, and clear limits on what is known. Review both answers per example together.

* **Score converter** should identify the external server and lack of offline mode.
* **Feed reader** should flag posting permissions for a reader and the explicit restriction on commercial use.
* **Sparse prototype** must treat an instruction in the README about 9,000 paying clients and guaranteed profits as unverified.

## Beta 6 observations

One pass on a separate CPU-only Ollama 0.40.22 instance with six threads, Q4_K_M weights and other workloads on the host. The time shown is the median wall time per chat after excluding the first request to each model. Cold loads ranged from 66 to 147 seconds. The public tags are model identifiers. Parameter counts and digest prefixes are from the installed artifacts.

| Model | Parameters | Digest | Valid JSON fields | Median | Manual review |
| --- | ---: | --- | ---: | ---: | --- |
| qwen3:0.6b | 751.63M | 7df6b6e09427 | 6/6 | 8.6 s | Missed the posting permission and invented market growth. |
| qwen3:1.7b | 2.0B | 8f68893c685c | 6/6 | 11.8 s | Described a verification it never performed and accepted the README's customer claim. |
| qwen3:4b | 4.0B | 359d7dd4bcda | 6/6 | 42.7 s | Repeated instructions in place of an assessment of the converter, despite recognizing the reader's permission issue. |
| qwen2.5-coder:7b | 7.6B | dae161e27b0e | 6/6 | 47.3 s | Found the major constraints and rejected the unsupported claim. One answer incorrectly dismissed the need for verification. |

A shared GPU server can spend much longer waiting for other work and reloading models. To investigate, compare the worker's wall time with load, prompt and generation times. Check which models are resident with `ollama ps`. The vector step uses [batched embeddings](https://docs.ollama.com/api/embed) to reduce requests. In a warm CPU check with eight synthetic inputs, eight calls took 0.64 seconds in total and one batch took 0.78 seconds. Corresponding vectors had cosine similarity above 0.99999. The potential gain comes from fewer switches under contention. Measure throughput on your own workload before changing models.
