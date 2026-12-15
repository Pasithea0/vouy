"use client";
import { createVouyAgent } from "libvouy/browser";

// Created once at module scope, as the README recommends.
const agent = createVouyAgent();

export default function AgentClient() {
  return <span id="libvouy-agent">{typeof agent.session}</span>;
}
