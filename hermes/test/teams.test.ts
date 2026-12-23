// The team layer over hosted rooms: what a window shows for a room, and what each verb hands the
// gateway. Driven against an in-memory room surface, so nothing here waits on a socket.

import assert from 'node:assert/strict'
import { test } from 'node:test'
import {
  approveTeam,
  continueTeam,
  createTeam,
  disbandTeam,
  listTeams,
  renameTeam,
  sendToTeam,
  setTeamMembers,
  stopTeam,
  TeamError,
  teamContext,
  teamLog,
  teamState,
} from '../src/teams.ts'
import { eventRow, FakeGroups, roomRow } from './fake-groups.ts'

function twoRooms(): FakeGroups {
  return new FakeGroups(
    [
      roomRow({
        roomId: 'room-1',
        name: 'Release room',
        members: [
          { memberId: 'm1', profile: 'default', handle: 'ada', displayName: 'Ada' },
          { memberId: 'm2', profile: 'work', handle: 'grace', displayName: 'Grace' },
        ],
        latestSeq: 4,
      }),
      roomRow({ roomId: 'room-2', name: 'Empty room', members: [], latestSeq: 0 }),
    ],
    {
      'room-1': [
        eventRow({
          roomId: 'room-1',
          seq: 1,
          kind: 'message.member',
          actor: { kind: 'member', id: 'm1', profile: 'default', displayName: 'Ada' },
          payload: { text: 'Ship it' },
          createdAt: 1_766_000_010,
        }),
        eventRow({
          roomId: 'room-1',
          seq: 2,
          kind: 'message.user',
          actor: { kind: 'user', id: 'desktop' },
          payload: { text: 'Looks good' },
          createdAt: 1_766_000_020,
        }),
        eventRow({ roomId: 'room-1', seq: 3, kind: 'turn.settled', payload: { status: 'ok' }, createdAt: 1_766_000_030 }),
        eventRow({
          roomId: 'room-1',
          seq: 4,
          kind: 'room.activity',
          payload: { status: 'bounded', reason_code: 'max_rounds', discussion_event_id: 'evt-1' },
          createdAt: 1_766_000_040,
        }),
      ],
    },
  )
}

test('listTeams maps members, seats and the newest sequence', async () => {
  const groups = twoRooms()
  const teams = await listTeams(groups)
  assert.equal(teams.length, 2)
  const [seated, empty] = teams
  assert.equal(seated.roomId, 'room-1')
  assert.equal(seated.name, 'Release room')
  assert.equal(seated.seats, 2)
  assert.equal(seated.latestSeq, 4)
  assert.deepEqual(
    seated.members.map((member) => [member.memberId, member.profile, member.handle, member.name]),
    [
      ['m1', 'default', 'ada', 'Ada'],
      ['m2', 'work', 'grace', 'Grace'],
    ],
  )
  assert.equal(seated.run, 'running')
  assert.equal(empty.seats, 0)
  assert.deepEqual(empty.members, [])
  assert.equal(empty.latestSeq, 0)
})

test('listTeams says who is running and how much is waiting', async () => {
  const groups = twoRooms()
  groups.drivers.set('room-2', {
    running: false,
    working: false,
    blocked: false,
    counts: {},
    pendingActions: [{ kind: 'approval', member_id: 'm1', request_id: 'req-9' }],
    memberActivity: [],
    peerRoutes: [],
  })
  const teams = await listTeams(groups)
  const empty = teams.find((team) => team.roomId === 'room-2')
  assert.equal(empty?.run, 'stopped')
  assert.equal(empty?.pending, 1)
})

test('a room whose gateway reports no driver reads unknown, not stopped', async () => {
  const groups = twoRooms()
  // `undefined` here is a gateway that says nothing about this room's driver at all.
  groups.drivers.set('room-1', undefined)
  const [team] = await listTeams(groups)
  assert.equal(team.run, 'unknown')
  assert.equal(team.pending, 0)
})

test('teamLog normalises what was said and what merely happened', async () => {
  const groups = twoRooms()
  const log = await teamLog(groups, 'room-1')
  assert.deepEqual(
    log.messages.map((said) => [said.seq, said.from, said.handle, said.text, said.kind]),
    [
      [1, 'Ada', 'default', 'Ship it', 'message.member'],
      [2, 'You', '', 'Looks good', 'message.user'],
      [3, 'Ada', 'default', 'the turn settled', 'turn.settled'],
      [4, 'Ada', 'default', 'bounded: max_rounds', 'room.activity'],
    ],
  )
  assert.equal(log.latestSeq, 4)
  assert.equal(log.hasMore, false)
})

test('teamLog of a room with no events is empty rather than a failure', async () => {
  const groups = twoRooms()
  const log = await teamLog(groups, 'room-2')
  assert.deepEqual(log.messages, [])
  assert.equal(log.cursor, 0)
  assert.equal(log.latestSeq, 0)
})

test('teamLog passes the window through to the room log', async () => {
  const groups = twoRooms()
  await teamLog(groups, 'room-1', { sinceSeq: 2, limit: 1, profile: 'work' })
  assert.deepEqual(groups.called('groups.log'), { roomId: 'room-1', sinceSeq: 2, limit: 1, profile: 'work' })
})

test('sendToTeam sends one message with an id of our minting', async () => {
  const groups = twoRooms()
  const sent = await sendToTeam(groups, 'room-1', '  hello room  ')
  const call = groups.called('groups.send')
  assert.equal(call?.roomId, 'room-1')
  assert.deepEqual(call?.payload, { text: 'hello room', thread_id: 'main' })
  assert.match(String(call?.eventId), /^vouy-evt-/)
  assert.equal(sent.seq, 5)
  assert.equal(sent.eventId, call?.eventId)
  assert.equal(sent.accepted, true)
})

test('sendToTeam refuses an unknown room before anything is sent', async () => {
  const groups = twoRooms()
  await assert.rejects(sendToTeam(groups, 'room-404', 'hello'), (error: unknown) => {
    assert.ok(error instanceof TeamError)
    assert.match((error as Error).message, /No team "room-404"/)
    return true
  })
  assert.equal(groups.called('groups.send'), undefined)
})

test('sendToTeam will not send nothing', async () => {
  const groups = twoRooms()
  await assert.rejects(sendToTeam(groups, 'room-1', '   '), /Nothing to say/)
})

test('stopTeam asks the room to stop and reports the turns cancelled', async () => {
  const groups = twoRooms()
  const stopped = await stopTeam(groups, 'room-1', { profile: 'work' })
  assert.deepEqual(groups.called('groups.stop'), { roomId: 'room-1', profile: 'work' })
  assert.equal(stopped.cancelled, 2)
})

test('continueTeam picks up the discussion the log stopped at', async () => {
  const groups = twoRooms()
  const carried = await continueTeam(groups, 'room-1')
  assert.deepEqual(groups.called('groups.continue'), { roomId: 'room-1', discussionEventId: 'evt-1' })
  assert.equal(carried.continued, true)
  assert.equal(carried.discussionEventId, 'evt-1')
})

test('continueTeam refuses a room that is not paused', async () => {
  const groups = twoRooms()
  await assert.rejects(continueTeam(groups, 'room-2'), /nothing to continue/)
  assert.equal(groups.called('groups.continue'), undefined)
})

test('disbandTeam breaks a room and says what went', async () => {
  const groups = twoRooms()
  const gone = await disbandTeam(groups, 'room-2')
  assert.deepEqual(groups.called('groups.disband'), { roomId: 'room-2' })
  assert.equal(gone.roomId, 'room-2')
  assert.equal(gone.disbandedAt, 1_766_000_200)
  assert.deepEqual(
    groups.rooms.map((room) => room.roomId),
    ['room-1'],
  )
})

test('disbandTeam refuses a room that is not there', async () => {
  const groups = twoRooms()
  await assert.rejects(disbandTeam(groups, 'room-404'), /No team "room-404"/)
  assert.equal(groups.called('groups.disband'), undefined)
})

test('teamState names what is waiting so a person can answer it', async () => {
  const groups = twoRooms()
  groups.drivers.set('room-1', {
    running: true,
    working: true,
    blocked: true,
    counts: { member_turns: 4 },
    pendingActions: [
      {
        kind: 'approval',
        member_id: 'm1',
        task_id: 'task-1',
        request_id: 'req-1',
        execution_generation: 2,
        approval: { command: 'npm test', description: 'Run the suite' },
      },
    ],
    memberActivity: [{ memberId: 'm1', status: 'running', tool: 'search', roundIndex: 2 }],
    lastError: 'boom',
    peerRoutes: [],
  })
  const state = await teamState(groups, 'room-1')
  assert.equal(state.run, 'running')
  assert.equal(state.working, true)
  assert.equal(state.blocked, true)
  assert.equal(state.counts.member_turns, 4)
  assert.deepEqual(state.actions, [
    {
      id: 'req-1',
      kind: 'approval',
      summary: 'npm test',
      memberId: 'm1',
      requestId: 'req-1',
      taskId: 'task-1',
      executionGeneration: 2,
      command: 'npm test',
      description: 'Run the suite',
    },
  ])
  assert.deepEqual(state.activity, [{ memberId: 'm1', status: 'running', tool: 'search', roundIndex: 2 }])
  assert.equal(state.lastError, 'boom')
  // The same room is paused at a cap, which is what `continueTeam` reads.
  assert.deepEqual(state.paused, { discussionEventId: 'evt-1', reason: 'max_rounds', seq: 4 })
})

test('approveTeam answers the action by its id', async () => {
  const groups = twoRooms()
  groups.drivers.set('room-1', {
    running: true,
    working: false,
    blocked: true,
    counts: {},
    pendingActions: [
      { kind: 'approval', member_id: 'm1', task_id: 'task-1', request_id: 'req-1', execution_generation: 2, approval: { command: 'npm test' } },
    ],
    memberActivity: [],
    peerRoutes: [],
  })
  const answered = await approveTeam(groups, 'room-1', 'req-1', 'Deny')
  assert.deepEqual(groups.called('groups.approve'), {
    roomId: 'room-1',
    memberId: 'm1',
    taskId: 'task-1',
    executionGeneration: 2,
    choice: 'deny',
    requestId: 'req-1',
  })
  assert.equal(answered.approved, true)
  assert.equal(answered.choice, 'deny')
  assert.equal(answered.action.summary, 'npm test')
})

test('approveTeam refuses an action that is not waiting, or not an approval', async () => {
  const groups = twoRooms()
  groups.drivers.set('room-1', {
    running: true,
    working: false,
    blocked: true,
    counts: {},
    pendingActions: [{ kind: 'retry', request_id: 'req-2' }],
    memberActivity: [],
    peerRoutes: [],
  })
  await assert.rejects(approveTeam(groups, 'room-1', 'req-404', 'once'), /no action "req-404" waiting/)
  await assert.rejects(approveTeam(groups, 'room-1', 'req-2', 'once'), /not an approval/)
  await assert.rejects(approveTeam(groups, 'room-1', 'req-2', 'yes please'), /"once" or "deny"/)
  assert.equal(groups.called('groups.approve'), undefined)
})

test('createTeam makes a room and seats the profiles given', async () => {
  const groups = twoRooms()
  const team = await createTeam(groups, '  Plan room ', ['work', 'default', 'work'])
  const call = groups.called('groups.create')
  assert.equal(call?.name, 'Plan room')
  assert.match(String(call?.roomId), /^vouy-/)
  assert.deepEqual(call?.members, [
    { memberId: 'work', profile: 'work', handle: 'work', displayName: 'work' },
    { memberId: 'default', profile: 'default', handle: 'default', displayName: 'default' },
  ])
  assert.equal(team.name, 'Plan room')
  assert.equal(team.seats, 2)
  assert.equal(team.latestSeq, 0)
  // A made room is a room: it is in the next list.
  assert.ok((await listTeams(groups)).some((row) => row.roomId === team.roomId))
})

test('createTeam refuses a roster the gateway would refuse', async () => {
  const groups = twoRooms()
  await assert.rejects(createTeam(groups, 'Lonely', ['default']), /between 2 and 6 seats/)
  await assert.rejects(createTeam(groups, '', ['a', 'b']), /needs a name/)
  assert.equal(groups.called('groups.create'), undefined)
})

test('renameTeam renames the room it found', async () => {
  const groups = twoRooms()
  const team = await renameTeam(groups, 'room-2', 'Quiet room')
  assert.equal(groups.called('groups.rename')?.name, 'Quiet room')
  assert.equal(team.name, 'Quiet room')
  assert.equal(team.roomId, 'room-2')
})

test('setTeamMembers replaces a roster fenced on the revision it read', async () => {
  const groups = twoRooms()
  const team = await setTeamMembers(groups, 'room-2', ['default', 'work'])
  const call = groups.called('groups.members.update')
  assert.equal(call?.expectedRevision, 1)
  assert.match(String(call?.eventId), /^vouy-evt-/)
  assert.equal(team.seats, 2)
  assert.deepEqual(
    team.members.map((member) => member.profile),
    ['default', 'work'],
  )
})

test('teamContext names the lead rather than only numbering it', async () => {
  const groups = twoRooms()
  groups.state = (() =>
    Promise.resolve({
      room: roomRow({
        roomId: 'room-1',
        name: 'Release room',
        members: [{ memberId: 'm1', profile: 'default', handle: 'ada', displayName: 'Ada' }],
      }),
      context: { purpose: 'Ship the release', notes: 'Ask before tagging', routing: 'lead', leadMemberId: 'm1' },
    })) as FakeGroups['state']
  const context = await teamContext(groups, 'room-1')
  assert.deepEqual(context, {
    purpose: 'Ship the release',
    notes: 'Ask before tagging',
    routing: 'lead',
    leadMemberId: 'm1',
    lead: 'Ada',
  })
})
