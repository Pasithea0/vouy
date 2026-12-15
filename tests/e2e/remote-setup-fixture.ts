import { expect } from "bun:test";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { runTeardownSync } from "../evals/eval-helpers";
import { type FakeWoozlitApi, type FakeWoozlitUser, startFakeWoozlitApi } from "./fixtures/fake-woozlit-api";

// The built-in runner's login and in-chat setup, for the sandbox tests.
// vouy reads `fakeLoginToken` as WOOZLIT_TOKEN. While VOUY_TEST_WOOZLIT_API_URL is
// honored, vouy sends `fakeApiToken` instead of the login (spec AC-30), so the fake
// answers the user check with 200, and any other token with 403.

/** The value vouy reads as WOOZLIT_TOKEN. It is fake, and the fake API refuses it. */
export const fakeLoginToken = "vouy-test-login";

/** The token the fake API signs in. vouy sends it while its test override is honored. */
export const fakeApiToken = "vouy-test-token";

export type SetupProject = { id: string; name: string };
export type SetupTeam = { id: string; slug: string; name: string; projects: SetupProject[] };

export const fakeTeam: SetupTeam = {
  id: "team_vouy_test",
  slug: "vouy-test-team",
  name: "vouy test team",
  projects: [{ id: "prj_vouy_test", name: "vouy-test-project" }],
};

export const fakeSecondTeam: SetupTeam = {
  id: "team_vouy_second",
  slug: "vouy-second-team",
  name: "vouy second team",
  projects: [{ id: "prj_vouy_second", name: "vouy-second-project" }],
};

export const fakeUser: FakeWoozlitUser = {
  id: "user_vouy_test",
  username: "vouy-test",
  email: "vouy-test@example.com",
  defaultTeamId: fakeTeam.id,
};
export const fakeOtherUser: FakeWoozlitUser = {
  id: "user_vouy_other",
  username: "vouy-other",
  email: "vouy-other@example.com",
  defaultTeamId: fakeTeam.id,
};

export type RemoteSetupFixture = {
  api: FakeWoozlitApi;
  /** The environment of an vouy process: its login, and the fake's loopback URL. */
  env: Record<string, string>;
  /** The config's remote section for one team and project of the fake, for a user. */
  remoteFor(team: SetupTeam, project: SetupProject, userId?: string): Record<string, string>;
  /** The remote section for the first team and its first project. */
  remote: Record<string, string>;
  stop(): void;
};

/** Computes `{vouy_home}/sandbox/state/{repoKey}` matching `consent.repoKey`. */
export function repoKeyFor(userId: string, repoRoot: string): string {
  const canonical = realpathSync(repoRoot);
  return createHash("sha256").update(`${userId}\n${canonical}`).digest("hex").slice(0, 16);
}

/** Writes `{home}/.vouy/sandbox/state/{repoKey}/consent.json` for a repository and destination. */
export function seedConsent(
  home: string,
  userId: string,
  repoRoot: string,
  teamId: string,
  projectId: string,
): void {
  const key = repoKeyFor(userId, repoRoot);
  const stateDir = join(realpathSync(home), ".vouy", "sandbox", "state", key);
  mkdirSync(stateDir, { recursive: true, mode: 0o700 });
  writeFileSync(
    join(stateDir, "consent.json"),
    `${JSON.stringify({
      version: 1,
      team_id: teamId,
      project_id: projectId,
      confirmed_at: "2026-11-22T10:00:00Z",
    })}\n`,
    { mode: 0o600 },
  );
}

/** Writes Woozlit CLI `auth.json` and optional `config.json` (`currentTeam`) in `home`. */
export function writeCliLoginAndTeam(
  home: string,
  options: { token?: string; currentTeam?: string } = {},
): void {
  const token = options.token ?? fakeLoginToken;
  for (const dir of [
    join(home, ".local", "share", "com.woozlit.cli"),
    join(home, "Library", "Application Support", "com.woozlit.cli"),
  ]) {
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "auth.json"), JSON.stringify({ token }));
    if (options.currentTeam !== undefined) {
      writeFileSync(join(dir, "config.json"), JSON.stringify({ currentTeam: options.currentTeam }));
    }
  }
}

/** Starts a fake Woozlit API. Stop it with `stop` when the test ends. */
export function startRemoteSetupFixture(
  options: { teams?: SetupTeam[]; user?: FakeWoozlitUser; macRoots?: string[]; padding?: { team: number; project: number } } = {},
): RemoteSetupFixture {
  const teams = options.teams ?? [fakeTeam];
  const user = options.user ?? fakeUser;
  const privateRoot = mkdtempSync(join(tmpdir(), "vouy-remote-setup-"));
  let api: FakeWoozlitApi | undefined;
  try {
    const activeApi = startFakeWoozlitApi({
      users: { [fakeApiToken]: user },
      teams: teams.map(({ id, slug, name }) => ({ id, slug, name })),
      projects: Object.fromEntries(teams.map((team) => [team.id, team.projects])),
      privateRoot,
      macRoots: options.macRoots,
      padding: options.padding,
      testToken: fakeApiToken,
    });
    api = activeApi;
    const remoteFor = (team: SetupTeam, project: SetupProject, userId = user.id) => ({
      backend: "woozlit",
      team_id: team.id,
      team_slug: team.slug,
      project_id: project.id,
      project_name: project.name,
      user_id: userId,
      confirmed_at: "2026-11-22T10:00:00Z",
    });
    return {
      api: activeApi,
      env: { WOOZLIT_TOKEN: fakeLoginToken, VOUY_TEST_WOOZLIT_API_URL: activeApi.url },
      remoteFor,
      remote: remoteFor(teams[0]!, teams[0]!.projects[0]!),
      stop() {
        runTeardownSync([
          ["api.stop", () => activeApi.stop()],
          ["rmSync(privateRoot)", () => rmSync(privateRoot, { recursive: true, force: true })],
        ]);
      },
    };
  } catch (err) {
    runTeardownSync(
      [
        ["api.stop", () => api?.stop()],
        ["rmSync(privateRoot)", () => rmSync(privateRoot, { recursive: true, force: true })],
      ],
      true,
    );
    throw err;
  }
}

/**
 * Checks, once per file, what the fake saw. The fake logs statuses, not
 * headers, so the proof is by status: the user check was answered, every
 * answer was a success (the fake signs in only the test token, so each
 * success carried it), no request was refused, and the login never appears.
 * A planted setup fault answers after the fake's sign-in check, so a user
 * check the test failed on purpose was signed in too.
 */
export function expectRemoteLoginNeverSent(api: FakeWoozlitApi): void {
  const userChecks = api.log.filter((entry) => entry.route === "user");
  expect(userChecks.length).toBeGreaterThan(0);
  const planted = (entry: (typeof userChecks)[number]) => entry.notes.some((note) => note.startsWith("fault: "));
  expect(userChecks.filter((entry) => !planted(entry)).map((entry) => entry.status)).toEqual(
    userChecks.filter((entry) => !planted(entry)).map(() => 200),
  );
  expect(api.log.filter((entry) => entry.status === 401 || entry.status === 403)).toEqual([]);
  expect(JSON.stringify(api.log)).not.toContain(fakeLoginToken);
}
