// The team layer over Hermes's hosted rooms: a room is a team, its roster the people seated in
// it, its log what was said. `gateway.ts` carries the verbs; this only names what a window shows.

import { randomUUID } from 'node:crypto'
import type {
  GroupActor,
  GroupContext,
  GroupDriverStatus,
  GroupEvent,
  GroupMember,
  GroupRoom,
  GroupState,
  GroupsApi,
} from './types.ts'

/** A refusal a person can read and act on: no such room, nothing to continue, not an approval. */
export class TeamError extends Error {}

/** Whether a room's driver is running. `unknown` is a gateway that reported no driver for it. */
export type TeamRun = 'running' | 'stopped' | 'unknown'

/** What a roster row means to a window: an id, the profile it answers as, and a name. */
export type TeamMember = {
  memberId: string
  profile?: string
  handle: string
  /** The member's own name, else its handle, else its id. */
  name: string
}

export type Team = {
  roomId: string
  name: string
  members: TeamMember[]
  /** How many people are seated: the roster's own length. */
  seats: number
  latestSeq: number
  run: TeamRun
  working: boolean
  blocked: boolean
  /** How many things are waiting on a person: approvals, retries, stalled preparations. */
  pending: number
  createdAt: number
  updatedAt: number
}

/** One thing a person can act on, with the id `approveTeam` takes back. */
export type TeamAction = {
  id: string
  kind: string
  summary: string
  memberId?: string
  requestId?: string
  taskId?: string
  executionGeneration?: number
  /** An approval's command or the words it uses to ask. */
  command?: string
  description?: string
}

/** A discussion stopped at its cap: what `continueTeam` needs to pick it up again. */
export type TeamPause = { discussionEventId: string; reason: string; seq: number }

export type TeamActivity = { memberId: string; status: string; tool?: string; roundIndex?: number }

export type TeamState = {
  roomId: string
  name: string
  run: TeamRun
  working: boolean
  blocked: boolean
  counts: Record<string, number>
  actions: TeamAction[]
  activity: TeamActivity[]
  lastError?: string | null
  /** The newest cap the discussion stopped at, when there is one to continue. */
  paused?: TeamPause
  context: TeamContext
}

/** A room's purpose and shared notes, with the lead named rather than only numbered. */
export type TeamContext = {
  purpose: string
  notes: string
  routing: 'everyone' | 'lead' | 'auto'
  leadMemberId: string
  lead: string
}

/** One line of a room's log, whatever it was. `at` is seconds, as the room log reports it. */
export type TeamMessage = {
  seq: number
  at: number
  /** A member's name, `You` for a person at a keyboard, else what the gateway calls itself. */
  from: string
  /** The handle or profile it came from, when the event names one. */
  handle: string
  text: string
  kind: string
}

export type TeamLog = { messages: TeamMessage[]; cursor: number; latestSeq: number; hasMore: boolean }

export type TeamSend = { seq: number; eventId: string; accepted: boolean; driverStarted: boolean }

/** How every verb is scoped: the profile whose store holds the rooms, when there is one. */
export type TeamOptions = { profile?: string }

/** A roster is 2 to 6 profiles on this gateway; the gateway refuses anything else, so we say it. */
const MIN_SEATS = 2
const MAX_SEATS = 6

/** The events one state read looks back over to find a discussion pause. */
const TAIL = 32

function scope(options: TeamOptions): { profile?: string } {
  return options.profile ? { profile: options.profile } : {}
}

function str(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value.trim() : undefined
}

function num(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {}
}

/** An id a window can hand back to `approveTeam`. */
function actionOf(raw: Record<string, unknown>, index: number): TeamAction {
  const approval = record(raw.approval)
  const kind = str(raw.kind) ?? 'action'
  const requestId = str(raw.request_id) ?? str(approval.request_id)
  const taskId = str(raw.task_id)
  const command = str(approval.command)
  const description = str(approval.description) ?? str(approval.reason)
  const named = command ?? description ?? (taskId ? `${kind} ${taskId}` : kind)
  return {
    id: requestId ?? taskId ?? `${kind}-${index + 1}`,
    kind,
    summary: named,
    memberId: str(raw.member_id),
    requestId,
    taskId,
    executionGeneration: num(raw.execution_generation),
    command,
    description,
  }
}

function memberOf(member: GroupMember): TeamMember {
  const memberId = member.memberId ?? member.profile ?? ''
  const handle = member.handle ?? member.profile ?? ''
  return {
    memberId,
    profile: member.profile,
    handle,
    name: member.displayName ?? (handle || memberId),
  }
}

function runOf(driver: GroupDriverStatus | undefined): TeamRun {
  if (!driver) return 'unknown'
  return driver.running ? 'running' : 'stopped'
}

function teamOf(room: GroupRoom, state?: GroupState): Team {
  const driver = state?.driverStatus
  const members = room.members.map(memberOf)
  return {
    roomId: room.roomId,
    name: room.name,
    members,
    seats: members.length,
    latestSeq: room.latestSeq ?? state?.room.latestSeq ?? 0,
    run: runOf(driver),
    working: driver?.working === true,
    blocked: driver?.blocked === true,
    pending: driver?.pendingActions.length ?? 0,
    createdAt: room.createdAt,
    updatedAt: room.updatedAt,
  }
}

function contextOf(context: GroupContext | undefined, members: TeamMember[]): TeamContext {
  const leadMemberId = context?.leadMemberId ?? ''
  const lead = members.find((member) => member.memberId === leadMemberId)?.name ?? ''
  return {
    purpose: context?.purpose ?? '',
    notes: context?.notes ?? '',
    routing: context?.routing ?? 'everyone',
    leadMemberId,
    lead,
  }
}

function actorOf(actor: GroupActor | undefined): { from: string; handle: string } {
  if (!actor) return { from: 'Hermes', handle: '' }
  if (actor.kind === 'user') return { from: 'You', handle: '' }
  const handle = actor.kind === 'member' ? actor.profile ?? '' : ''
  return { from: actor.displayName ?? (handle || actor.kind), handle }
}

/** An event's words: its text when it has some, else one short line about what happened. */
function spoken(kind: string, payload: Record<string, unknown>): string {
  const said = str(payload.text)
  switch (kind) {
    case 'message.user':
    case 'message.member':
      return said ?? ''
    case 'turn.started':
      return 'started a turn'
    case 'turn.tools': {
      const names = (Array.isArray(payload.tools) ? payload.tools : [])
        .map((tool) => str(record(tool).name) ?? str(tool) ?? '')
        .filter((name) => name !== '')
      return names.length ? `${names.length} tools: ${names.join(', ')}` : 'used tools'
    }
    case 'turn.settled':
      return str(payload.status) === 'failed' ? 'the turn failed' : 'the turn settled'
    case 'turn.failed':
      return str(payload.error) ?? 'the turn failed'
    case 'turn.cancelled':
      return 'the turn was cancelled'
    case 'turn.deferred':
      return 'the turn went back in the queue'
    case 'turn.reassigned':
      return 'the turn went to another member'
    case 'room.activity': {
      const status = str(payload.status) ?? 'activity'
      const reason = str(payload.reason_code)
      return reason ? `${status}: ${reason}` : status
    }
    case 'room.continued':
      return 'the discussion carried on'
    case 'room.assignment':
      return 'the room handed the discussion on'
    case 'room.routed':
      return 'the discussion moved on'
    case 'room.stop_requested':
      return 'someone asked the room to stop'
    case 'room.renamed':
      return `renamed to ${str(payload.name) ?? 'something else'}`
    case 'room.members_changed':
      return 'the roster changed'
    case 'room.context_set':
      return 'the purpose was set'
    case 'room.created':
      return 'the room was made'
    case 'room.disbanded':
      return 'the room was disbanded'
    case 'member.unavailable':
      return 'a member went unavailable'
    case 'authority.claimed':
      return 'this gateway took authority'
    case 'authority.lost':
      return 'this gateway lost authority'
    default:
      return said ?? ''
  }
}

function messageOf(event: GroupEvent): TeamMessage {
  const who = actorOf(event.actor)
  return {
    seq: event.seq,
    at: event.createdAt,
    from: who.from,
    handle: who.handle,
    text: spoken(event.kind, record(event.payload)),
    kind: event.kind,
  }
}

/** A room that is not in `groups.list` is no room at all: every verb refuses before it writes. */
async function requireRoom(groups: GroupsApi, roomId: string, options: TeamOptions): Promise<GroupRoom> {
  const wanted = roomId.trim()
  if (!wanted) throw new TeamError('Which team? A room id is needed.')
  const { rooms } = await groups.list(scope(options))
  const room = rooms.find((row) => row.roomId === wanted)
  if (!room) throw new TeamError(`No team "${wanted}" on this Hermes.`)
  return room
}

function rosterOf(profiles: string[]): GroupMember[] {
  const wanted = [...new Set(profiles.map((profile) => profile.trim()).filter((profile) => profile !== ''))]
  if (wanted.length < MIN_SEATS) {
    throw new TeamError(`A team needs between ${MIN_SEATS} and ${MAX_SEATS} seats; give at least ${MIN_SEATS} profiles.`)
  }
  if (wanted.length > MAX_SEATS) {
    throw new TeamError(`A team needs between ${MIN_SEATS} and ${MAX_SEATS} seats; that was ${wanted.length}.`)
  }
  return wanted.map((profile) => ({ memberId: profile, profile, handle: profile, displayName: profile }))
}

function eventIdOf(): string {
  return `vouy-evt-${randomUUID()}`
}

/**
 * The newest cap a discussion stopped at. A `room.activity` marked `bounded` is the room saying it
 * paused rather than finished; anything newer that is not a bound means it is not waiting on us.
 */
async function pauseOf(groups: GroupsApi, roomId: string, options: TeamOptions): Promise<TeamPause | undefined> {
  const log = await groups.log(roomId, { ...scope(options), limit: TAIL })
  const last = [...log.events].reverse().find((event) => event.kind === 'room.activity')
  if (!last) return undefined
  const payload = record(last.payload)
  if (str(payload.status) !== 'bounded') return undefined
  const discussionEventId = str(payload.discussion_event_id) ?? last.eventId
  return { discussionEventId, reason: str(payload.reason_code) ?? 'rounds', seq: last.seq }
}

/** Every team, with its roster, its newest sequence and the driver's word for it. */
export async function listTeams(
  groups: GroupsApi,
  options: TeamOptions & { limit?: number } = {},
): Promise<Team[]> {
  const { rooms } = await groups.list({ ...scope(options), limit: options.limit })
  const teams: Team[] = []
  for (const room of rooms) {
    // One state read per room: the running word is the driver's, and a room that will not answer
    // its state is still a room to list, so it reads `unknown` rather than vanishing.
    const state = await groups.state(room.roomId, scope(options)).catch(() => undefined)
    teams.push(teamOf(room, state))
  }
  return teams
}

/** One room as a window shows it: the driver's word, what is waiting, and what it is for. */
export async function teamState(
  groups: GroupsApi,
  roomId: string,
  options: TeamOptions = {},
): Promise<TeamState> {
  await requireRoom(groups, roomId, options)
  const state = await groups.state(roomId, scope(options))
  const driver = state.driverStatus
  const members = state.room.members.map(memberOf)
  return {
    roomId: state.room.roomId,
    name: state.room.name,
    run: runOf(driver),
    working: driver?.working === true,
    blocked: driver?.blocked === true,
    counts: driver?.counts ?? {},
    actions: (driver?.pendingActions ?? []).map(actionOf),
    activity: (driver?.memberActivity ?? []).map((row) => ({
      memberId: row.memberId,
      status: row.status,
      tool: row.tool,
      roundIndex: row.roundIndex,
    })),
    lastError: driver?.lastError ?? undefined,
    paused: await pauseOf(groups, roomId, options).catch(() => undefined),
    context: contextOf(state.context, members),
  }
}

/** What a room is for: the purpose and notes every member's turn carries, with its lead named. */
export async function teamContext(
  groups: GroupsApi,
  roomId: string,
  options: TeamOptions = {},
): Promise<TeamContext> {
  await requireRoom(groups, roomId, options)
  const state = await groups.state(roomId, scope(options))
  return contextOf(state.context, state.room.members.map(memberOf))
}

/** The log, normalised: what it says, who said it, and the kind a window can colour by. */
export async function teamLog(
  groups: GroupsApi,
  roomId: string,
  options: TeamOptions & { sinceSeq?: number; limit?: number } = {},
): Promise<TeamLog> {
  await requireRoom(groups, roomId, options)
  const log = await groups.log(roomId, {
    ...scope(options),
    sinceSeq: options.sinceSeq,
    limit: options.limit,
  })
  return {
    messages: log.events.map(messageOf),
    cursor: log.cursor,
    latestSeq: log.latestSeq,
    hasMore: log.hasMore,
  }
}

/** Say one thing in a room. Resolves when the gateway admitted it, not when a member answered. */
export async function sendToTeam(
  groups: GroupsApi,
  roomId: string,
  words: string,
  options: TeamOptions = {},
): Promise<TeamSend> {
  const said = words.trim()
  if (!said) throw new TeamError('Nothing to say: a message needs some words.')
  await requireRoom(groups, roomId, options)
  const answer = await groups.send(
    roomId,
    { text: said, thread_id: 'main' },
    { ...scope(options), eventId: eventIdOf() },
  )
  return {
    seq: answer.event.seq,
    eventId: answer.clientEventId ?? answer.event.eventId,
    accepted: answer.accepted,
    driverStarted: answer.driverStarted,
  }
}

/** Make a room and seat the profiles given. The id is ours to choose, so it names the maker. */
export async function createTeam(
  groups: GroupsApi,
  name: string,
  profiles: string[],
  options: TeamOptions = {},
): Promise<Team> {
  const called = name.trim()
  if (!called) throw new TeamError('A team needs a name.')
  const members = rosterOf(profiles)
  const room = await groups.create({
    roomId: `vouy-${Date.now().toString(36)}-${randomUUID().slice(0, 8)}`,
    name: called,
    members,
    ...scope(options),
  })
  return teamOf(room)
}

export async function renameTeam(
  groups: GroupsApi,
  roomId: string,
  name: string,
  options: TeamOptions = {},
): Promise<Team> {
  const called = name.trim()
  if (!called) throw new TeamError('A team needs a name.')
  await requireRoom(groups, roomId, options)
  const room = await groups.rename(roomId, called, { ...scope(options), eventId: eventIdOf() })
  return teamOf(room)
}

/** Replace the roster. Fenced on the revision the room is at, so a room that moved is refused. */
export async function setTeamMembers(
  groups: GroupsApi,
  roomId: string,
  profiles: string[],
  options: TeamOptions = {},
): Promise<Team> {
  const members = rosterOf(profiles)
  await requireRoom(groups, roomId, options)
  const before = await groups.state(roomId, scope(options))
  const room = await groups.membersUpdate(roomId, {
    eventId: eventIdOf(),
    expectedRevision: before.room.revision,
    members,
    ...scope(options),
  })
  return teamOf(room)
}

export async function stopTeam(
  groups: GroupsApi,
  roomId: string,
  options: TeamOptions = {},
): Promise<{ cancelled: number }> {
  await requireRoom(groups, roomId, options)
  return groups.stop(roomId, scope(options))
}

/** Pick a paused discussion back up. Which pause is read from the log, not asked of the caller. */
export async function continueTeam(
  groups: GroupsApi,
  roomId: string,
  options: TeamOptions = {},
): Promise<{ continued: boolean; discussionEventId: string; at: number }> {
  await requireRoom(groups, roomId, options)
  const pause = await pauseOf(groups, roomId, options)
  if (!pause) throw new TeamError(`Team "${roomId}" is not paused at a cap: there is nothing to continue.`)
  const answer = await groups.continue(roomId, pause.discussionEventId, scope(options))
  return { continued: answer.continued, discussionEventId: pause.discussionEventId, at: answer.event.createdAt }
}

/** Answer one waiting action. `choice` is the gateway's own word: `once` or `deny`. */
export async function approveTeam(
  groups: GroupsApi,
  roomId: string,
  actionId: string,
  choice: string,
  options: TeamOptions = {},
): Promise<{ approved: boolean; action: TeamAction; choice: string }> {
  const answer = choice.trim().toLowerCase()
  if (answer !== 'once' && answer !== 'deny') {
    throw new TeamError(`Answer an action with "once" or "deny", not "${choice}".`)
  }
  const state = await teamState(groups, roomId, options)
  const action = state.actions.find((row) => row.id === actionId)
  if (!action) throw new TeamError(`Team "${roomId}" has no action "${actionId}" waiting.`)
  if (action.kind !== 'approval' || !action.requestId) {
    throw new TeamError(`"${actionId}" is a ${action.kind}, not an approval: only approvals are answered this way.`)
  }
  const result = await groups.approve(roomId, {
    memberId: action.memberId ?? '',
    taskId: action.taskId ?? '',
    executionGeneration: action.executionGeneration ?? 0,
    choice: answer,
    requestId: action.requestId,
    ...scope(options),
  })
  return { approved: result.approved, action, choice: answer }
}

/** Break a room for good: its log, its seats and its id all go. */
export async function disbandTeam(
  groups: GroupsApi,
  roomId: string,
  options: TeamOptions = {},
): Promise<{ roomId: string; disbandedAt: number; idempotent: boolean }> {
  await requireRoom(groups, roomId, options)
  const tombstone = await groups.disband(roomId, scope(options))
  return { roomId: tombstone.roomId, disbandedAt: tombstone.disbandedAt, idempotent: tombstone.idempotent }
}
