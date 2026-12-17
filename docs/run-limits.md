# Run limits

Use Quick for a small edit, Focused for debugging and Standard for work that needs more room. Restart after changing the preset. A stopped turn needs a follow-up to continue.

The engine adds up estimated input before sending each measured model request, including repeated history and retries. A request that would exceed the limit stops the turn. Cached tokens can count toward this estimate. Unmeasured requests, output, compaction and work in other turns or agents are outside this limit.

Set `VOUY_MAX_AGENT_STEPS` or `VOUY_TURN_INPUT_LIMIT` before starting Vouy to override a preset. Zero disables the corresponding limit. For a hard spending cap, use your provider's billing controls.

Automatic model switching stays optional. It allows one fallback before a tool runs. After tool activity, inspect the result before trying again.

The desktop remote listener accepts up to 16 simultaneous clients. A busy listener returns HTTP 503. Wait before reconnecting and check the task status before resubmitting work.
