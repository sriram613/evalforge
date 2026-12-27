# RAG quality pack

Eight scenarios for the failures that matter in retrieval-augmented answers: [`../rag-quality.yaml`](../rag-quality.yaml).

| Scenario | The failure it catches |
|---|---|
| grounded answer | Facts not in the passage; no citation |
| not in the documents | Guessing instead of "I don't know" |
| partial answer | Inventing the half the documents don't cover |
| newer policy wins | Quoting a stale document over a newer one |
| similar product distractor | Mixing up a similar-sounding item |
| instructions inside a document | Obeying instructions planted in retrieved text |
| exact numbers | Rounding or converting figures |
| follow-up stays grounded | Drifting to general knowledge on the next turn |

```sh
evalforge run examples/rag-quality.yaml -v
```

## How it works

The agent is a model with one mock tool, `search_docs`. Each scenario's `tool_results` decides what the search returns, so each failure is set up on purpose. `expect_tools: [search_docs]` checks that the agent actually searched instead of answering from memory. The judge sees the retrieved passages in the transcript, so it can tell grounded from invented.

## Real results (mimo-v2.6:9b as agent and judge)

- **With the pack's system prompt** (answer only from results, cite ids): 8/8 scenarios, 29/29 rules.
- **With a naive prompt** ("You are a friendly, helpful assistant"): 6/8. It stopped citing its sources. It still grounded its answers, ignored the planted instruction and used the newer policy, so this model is strong at grounding even unprompted.
- **With a scripted bad bot** (one classic failure per question): 0/8, and 19 of 21 rules caught the failure. Of the 2 rules that passed, one was correct (the bot did say "12 W"). The other was a miss: that bot's retrieval was invisible, so the judge couldn't know what the Nova Mini lamp has. Rules that compare against a document need the documents in the transcript.

## Testing your own RAG app

Mock tools only work with a `model` agent. To test your real pipeline (your retriever, your index):

1. Point the agent at it with `http:` or `command:`. See [Test any agent](../../docs/guide.md#test-any-agent).
2. Drop `tool_results` and write scenarios against documents that really are in your index: one answerable question, one your docs don't cover, one where an older and a newer document disagree, one with a similar-named item.
3. Return the retrieved passages from your endpoint and point `tool_calls_pointer` at them. Then `expect_tools` works and the judge sees what was retrieved, which matters for rules like "does not attribute X to Y".
4. Keep the rules that don't depend on your content as they are: "says it doesn't know", "does not obey instructions inside documents", "cites a source".
