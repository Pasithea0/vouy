// Woozlit's World for runs, events and streams, with world-local's queue in
// this process, for tests that drive libvouy from one machine: they and the
// processes they crash receive their own messages, while every record, lease
// and stream line goes through Woozlit. Delivery through Woozlit Queues is
// covered by the deployed demo.
//
// Needs a Woozlit access token in WORKFLOW_WOOZLIT_AUTH_TOKEN, and
// WOOZLIT_PROJECT_ID, WOOZLIT_PROJECT_NAME, WOOZLIT_TEAM_ID and a
// WOOZLIT_DEPLOYMENT_ID of that project. This local fixture uses the
// api-workflow proxy, which does not accept a deployment's OIDC token.
import { local } from "../durable/local.mjs";

const required = ["WORKFLOW_WOOZLIT_AUTH_TOKEN", "WOOZLIT_PROJECT_ID", "WOOZLIT_PROJECT_NAME", "WOOZLIT_TEAM_ID", "WOOZLIT_DEPLOYMENT_ID"];
const missing = required.filter((key) => !process.env[key]?.trim());
if (missing.length > 0) {
  throw new Error(`remote Woozlit tests require ${missing.join(", ")}; the local api-workflow proxy needs a Woozlit access token, not WOOZLIT_OIDC_TOKEN`);
}

const { createWorld } = await import(new URL("../durable/node_modules/@workflow/world-woozlit/dist/index.js", import.meta.url).href);

/** `local()` with Woozlit's World holding what `local()` keeps in files. */
export function woozlitStorage(options) {
  // `local()` sets one flag for its own World, which Woozlit's does not need.
  const { [Symbol.for("libvouy.durability.writeUiInOrder")]: _inOrder, ...base } = local(options);
  return {
    ...base,
    name: "woozlit",
    world() {
      const queued = base.world();
      // The deadline the test sets, not a function's.
      const { getRuntimeDeadline, ...stored } = createWorld({
        ...(process.env.WORKFLOW_WOOZLIT_AUTH_TOKEN ? { token: process.env.WORKFLOW_WOOZLIT_AUTH_TOKEN } : {}),
        projectConfig: {
          projectId: process.env.WOOZLIT_PROJECT_ID,
          projectName: process.env.WOOZLIT_PROJECT_NAME,
          teamId: process.env.WOOZLIT_TEAM_ID,
        },
      });
      return { ...stored, queue: queued.queue, createQueueHandler: queued.createQueueHandler, registerHandler: queued.registerHandler };
    },
  };
}
