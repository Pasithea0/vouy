// An in-memory hosted-room surface for the ACP and CLI tests: the verbs, the little state a pane
// can notice (a made room, a renamed one, a disbanded one), and every call recorded.

import type {
  GroupCapabilities,
  GroupDriverStatus,
  GroupEvent,
  GroupList,
  GroupMemberInput,
  GroupRoom,
  GroupState,
  GroupsApi,
} from '../src/types.ts'

export type GroupsCall = { method: string; params: Record<string, unknown> }

/** A room as a test writes one: whatever a test does not say, the gateway would have filled in. */
export function roomRow(over: Partial<GroupRoom> & { roomId: string; name: string }): GroupRoom {
  return {
    members: [],
    authorityGatewayId: 'gw-1',
    authorityEpoch: 1,
    revision: 1,
    createdAt: 1_766_000_000,
    updatedAt: 1_766_000_100,
    latestSeq: 0,
    idempotent: false,
    ...over,
  }
}

/** One room event, in our own camelCase, as `groups.log` maps it. */
export function eventRow(over: Partial<GroupEvent> & { roomId: string; seq: number; kind: string }): GroupEvent {
  return {
    eventId: `evt-${over.seq}`,
    actor: { kind: 'member', id: 'm1', profile: 'default', displayName: 'Ada' },
    payload: {},
    createdAt: 1_766_000_000 + over.seq,
    idempotent: false,
    ...over,
  }
}

const IDLE: GroupDriverStatus = {
  running: true,
  working: false,
  blocked: false,
  counts: {},
  pendingActions: [],
  memberActivity: [],
  peerRoutes: [],
}

export class FakeGroups implements GroupsApi {
  readonly rooms: GroupRoom[]
  readonly events: Map<string, GroupEvent[]>
  /** A room mapped here answers that driver; a room absent here answers a plain running one. */
  readonly drivers = new Map<string, GroupDriverStatus | undefined>()
  readonly calls: GroupsCall[] = []
  stopAnswer = { cancelled: 2 }

  constructor(rooms?: GroupRoom[], events: Record<string, GroupEvent[]> = {}) {
    this.rooms = rooms ?? [
      roomRow({
        roomId: 'room-1',
        name: 'Release room',
        members: [{ memberId: 'm1', profile: 'default', handle: 'ada', displayName: 'Ada' }],
        latestSeq: 2,
      }),
    ]
    this.events = new Map(Object.entries(events))
  }

  /** What a test asks the surface about itself. */
  called(method: string): Record<string, unknown> | undefined {
    return this.calls.filter((call) => call.method === method).at(-1)?.params
  }

  capabilities(): Promise<GroupCapabilities> {
    this.calls.push({ method: 'groups.capabilities', params: {} })
    return Promise.resolve({
      protocolVersion: 1,
      driver: true,
      persistentProcess: true,
      authorityGatewayId: 'gw-1',
      features: ['room_identity', 'monotonic_log'],
      methods: [],
      maxLogLimit: 500,
      seatableProfiles: ['default', 'work'],
    })
  }

  list(options?: Record<string, unknown>): Promise<GroupList> {
    this.calls.push({ method: 'groups.list', params: options ?? {} })
    return Promise.resolve({ rooms: this.rooms, nextOffset: null })
  }

  listAll(options?: Record<string, unknown>): Promise<GroupList> {
    this.calls.push({ method: 'groups.list_all', params: options ?? {} })
    return Promise.resolve({ rooms: this.rooms, nextOffset: null })
  }

  create(input: { roomId: string; name: string; members: GroupMemberInput[]; profile?: string }): Promise<GroupRoom> {
    this.calls.push({ method: 'groups.create', params: { ...input } })
    const made = roomRow({ roomId: input.roomId, name: input.name, members: input.members, revision: 0 })
    this.rooms.push(made)
    return Promise.resolve(made)
  }

  state(roomId: string, options?: Record<string, unknown>): Promise<GroupState> {
    this.calls.push({ method: 'groups.state', params: { roomId, ...options } })
    const room = this.room(roomId)
    return Promise.resolve({
      room,
      driverStatus: this.drivers.has(roomId) ? this.drivers.get(roomId) : IDLE,
      context: { purpose: '', notes: '', routing: 'everyone', leadMemberId: '' },
      changeEvents: true,
    })
  }

  send(
    roomId: string,
    payload: Record<string, unknown>,
    options?: Record<string, unknown>,
  ): Promise<{ event: GroupEvent; clientEventId?: string; accepted: boolean; driverStarted: boolean }> {
    this.calls.push({ method: 'groups.send', params: { roomId, payload, ...options } })
    const room = this.room(roomId)
    room.latestSeq = (room.latestSeq ?? 0) + 1
    const event = eventRow({
      roomId,
      seq: room.latestSeq,
      kind: 'message.user',
      actor: { kind: 'user', id: 'desktop' },
      payload,
    })
    this.events.set(roomId, [...(this.events.get(roomId) ?? []), event])
    const eventId = typeof options?.eventId === 'string' ? options.eventId : event.eventId
    return Promise.resolve({ event, clientEventId: eventId, accepted: true, driverStarted: true })
  }

  rename(roomId: string, name: string, options: { eventId: string; profile?: string }): Promise<GroupRoom> {
    this.calls.push({ method: 'groups.rename', params: { roomId, name, ...options } })
    const room = this.room(roomId)
    room.name = name
    room.revision += 1
    return Promise.resolve(room)
  }

  membersUpdate(
    roomId: string,
    input: { eventId: string; expectedRevision: number; members: GroupMemberInput[]; profile?: string },
  ): Promise<GroupRoom> {
    this.calls.push({ method: 'groups.members.update', params: { roomId, ...input } })
    const room = this.room(roomId)
    room.members = input.members
    room.revision = input.expectedRevision + 1
    return Promise.resolve(room)
  }

  context(roomId: string, input: Record<string, unknown>): Promise<{ context: GroupState['context']; event: GroupEvent }> {
    this.calls.push({ method: 'groups.context', params: { roomId, ...input } })
    const context = {
      purpose: String(input.purpose ?? ''),
      notes: String(input.notes ?? ''),
      routing: (input.routing ?? 'everyone') as 'everyone' | 'lead' | 'auto',
      leadMemberId: typeof input.leadMemberId === 'string' ? input.leadMemberId : undefined,
    }
    return Promise.resolve({ context, event: eventRow({ roomId, seq: 99, kind: 'context' }) })
  }

  log(
    roomId: string,
    options?: { sinceSeq?: number; limit?: number },
  ): Promise<{ events: GroupEvent[]; cursor: number; latestSeq: number; hasMore: boolean }> {
    this.calls.push({ method: 'groups.log', params: { roomId, ...options } })
    this.room(roomId)
    const all = this.events.get(roomId) ?? []
    const after = all.filter((event) => event.seq > (options?.sinceSeq ?? 0))
    const events = after.slice(0, options?.limit ?? all.length)
    return Promise.resolve({
      events,
      cursor: events.at(-1)?.seq ?? options?.sinceSeq ?? 0,
      latestSeq: all.at(-1)?.seq ?? 0,
      hasMore: after.length > events.length,
    })
  }

  disband(roomId: string, options?: Record<string, unknown>): Promise<{ roomId: string; disbandedAt: number; idempotent: boolean }> {
    this.calls.push({ method: 'groups.disband', params: { roomId, ...options } })
    const room = this.room(roomId)
    this.rooms.splice(this.rooms.indexOf(room), 1)
    return Promise.resolve({ roomId, disbandedAt: 1_766_000_200, idempotent: false })
  }

  stop(roomId: string, options?: Record<string, unknown>): Promise<{ cancelled: number }> {
    this.calls.push({ method: 'groups.stop', params: { roomId, ...options } })
    this.room(roomId)
    return Promise.resolve(this.stopAnswer)
  }

  continue(
    roomId: string,
    discussionEventId: string,
    options?: Record<string, unknown>,
  ): Promise<{ continued: boolean; event: GroupEvent }> {
    this.calls.push({ method: 'groups.continue', params: { roomId, discussionEventId, ...options } })
    this.room(roomId)
    return Promise.resolve({
      continued: true,
      event: eventRow({ roomId, seq: 50, kind: 'room.continued', createdAt: 1_766_000_500 }),
    })
  }

  approve(
    roomId: string,
    input: { memberId: string; taskId: string; executionGeneration: number; choice: string; requestId: string },
  ): Promise<{ approved: boolean; result: Record<string, unknown> }> {
    this.calls.push({ method: 'groups.approve', params: { roomId, ...input } })
    this.room(roomId)
    return Promise.resolve({ approved: true, result: { choice: input.choice } })
  }

  private room(roomId: string): GroupRoom {
    const found = this.rooms.find((room) => room.roomId === roomId)
    if (!found) throw new Error(`No room ${roomId}`)
    return found
  }
}
