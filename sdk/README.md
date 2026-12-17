# Vouy SDK

Use `@vouy/sdk` to embed Vouy in a Node or browser app. The package is staged locally. The native library still uses the libvouy ABI.

```js
import { createVouyAgent, createVouyEngine } from "@vouy/sdk";
```

Use the Node entry for native tools and the browser entry for WebAssembly. Keep provider credentials on a trusted server.

The SDK declares Apache-2.0. Verify the licenses of native and WebAssembly payloads separately before distribution.
