// "libvouy" under bundler resolution without the "node" condition: the
// "default" export condition, which is the browser entry.
import { createVouyAgent, memory } from "libvouy";
// @ts-expect-error without the "node" condition, "libvouy" is the browser entry, which has no getBackendInfo()
import { getBackendInfo } from "libvouy";

createVouyAgent({ apiKey: "<short-lived credential>", durability: memory(), wasm: "/vouy-core.wasm" });
// @ts-expect-error backend selection belongs to the Node.js entry
createVouyAgent({ backend: "native" });

void getBackendInfo;
