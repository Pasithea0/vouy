//! Framework-agnostic Crew teammate resolution, input-field mutex locking,
//! and parallel Swarm Coordinator (`MissionControlSnapshot` ViewModel) for Vouy Glide.
//!
//! Zero GPUI dependencies.

pub mod coordinator;
pub mod locks;
pub mod teammate;

pub use coordinator::{
    AgentState, CursorHalo, HALO_PALETTE, MAX_SWARM_TASKS, MIN_SWARM_TASKS,
    MissionControlSnapshot, MissionControlTaskCard, SwarmCoordinator, SwarmError, SwarmKind,
    SwarmTask, TaskSpec,
};
pub use locks::{InputLockManager, LockError, LockLease, LockTarget};
pub use teammate::{MentionError, TeammateSpec, resolve_mentions};

#[cfg(test)]
mod tests {
    use super::*;
    use glide_core::{ControlMode, SpaceId, SpaceKind, parse_command};

    fn sample_crew() -> Vec<TeammateSpec> {
        vec![
            TeammateSpec {
                id: "nova".into(),
                name: "Nova".into(),
                role: "Researcher".into(),
                voice_id: Some("af_heart".into()),
                voice_speed: Some(1.05),
                voice_pitch: Some(0.0),
                harness: Some("native".into()),
                model: Some("gemini-2.5-flash".into()),
                default_space: Some("local:ghost".into()),
                ghost_default: true,
                toolkits: vec!["github".into()],
            },
            TeammateSpec {
                id: "atlas".into(),
                name: "Atlas".into(),
                role: "Builder".into(),
                voice_id: Some("am_adam".into()),
                voice_speed: Some(1.0),
                voice_pitch: Some(-0.05),
                harness: Some("vouy-acp".into()),
                model: None,
                default_space: Some("vm:omarchy".into()),
                ghost_default: false,
                toolkits: vec!["notion".into(), "linear".into()],
            },
            TeammateSpec {
                id: "pixel".into(),
                name: "Pixel Mate".into(),
                role: "Designer".into(),
                voice_id: None,
                voice_speed: None,
                voice_pitch: None,
                harness: None,
                model: None,
                default_space: Some("cloud:instabox".into()),
                ghost_default: true,
                toolkits: vec![],
            },
        ]
    }

    #[test]
    fn teammate_serde_defaults_and_space_resolution() {
        let legacy_json = r#"{"id":"qa-mate","name":"QA mate","role":"QA"}"#;
        let parsed: TeammateSpec = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.toolkits, Vec::<String>::new());
        assert!(!parsed.ghost_default);
        assert_eq!(parsed.resolved_space(), SpaceId::local(ControlMode::Live));

        let crew = sample_crew();
        assert_eq!(crew[0].resolved_space(), SpaceId::local(ControlMode::Ghost));
        assert_eq!(crew[1].resolved_space(), SpaceId::vm("omarchy"));
        assert_eq!(crew[2].resolved_space(), SpaceId::cloud("instabox"));
        assert!(crew[0].validate_voice().is_ok());
    }

    #[test]
    fn mention_resolution_rejects_unknown_and_expands_all() {
        let crew = sample_crew();

        let ast = parse_command("/swarm @Nova check pricing and @pixel-mate draft layout");
        let resolved = resolve_mentions(&ast, &crew).unwrap();
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].id, "nova");
        assert_eq!(resolved[1].id, "pixel");

        let all_ast = parse_command("/swarm @all audit the release");
        let all_resolved = resolve_mentions(&all_ast, &crew).unwrap();
        assert_eq!(all_resolved.len(), 3);

        let unknown_ast = parse_command("/swarm @Nova and @phantom handle it");
        let err = resolve_mentions(&unknown_ast, &crew).unwrap_err();
        assert!(matches!(err, MentionError::UnknownTeammate { name, .. } if name == "phantom"));

        let all_plus_unknown = parse_command("/swarm @all @ghostbot");
        assert!(matches!(
            resolve_mentions(&all_plus_unknown, &crew),
            Err(MentionError::UnknownTeammate { name, .. }) if name == "ghostbot"
        ));
    }

    #[test]
    fn input_lock_manager_prevents_window_and_field_collisions() {
        let mut locks = InputLockManager::new();
        let win = LockTarget::window("local:live", "chrome-1");
        let field_a = LockTarget::input_field("local:live", "chrome-1", "search");
        let field_b = LockTarget::input_field("local:live", "chrome-1", "email");

        // Different fields in the same window may be locked simultaneously by different agents.
        locks.try_acquire("nova", field_a.clone(), 100).unwrap();
        locks.try_acquire("atlas", field_b.clone(), 101).unwrap();
        assert_eq!(locks.active_count(), 2);

        // Same field contention rejected.
        assert!(matches!(
            locks.try_acquire("pixel", field_a.clone(), 102),
            Err(LockError::AlreadyLocked { held_by, .. }) if held_by == "nova"
        ));

        // Window lock conflicts with an existing field lock held by another agent.
        assert!(matches!(
            locks.try_acquire("pixel", win.clone(), 103),
            Err(LockError::AlreadyLocked { .. })
        ));

        // Batch acquisition rolls back on conflict.
        let field_c = LockTarget::input_field("local:live", "chrome-1", "notes");
        assert!(locks
            .try_acquire_batch("pixel", &[field_c.clone(), field_a.clone()], 104)
            .is_err());
        assert!(locks.holder_of(&field_c).is_none());

        // Releasing wrong owner rejected.
        assert!(locks.release("atlas", &field_a).is_err());

        // Release all clears held locks cleanly.
        assert_eq!(locks.release_all("nova"), 1);
        assert_eq!(locks.release_all("atlas"), 1);
        locks.try_acquire("pixel", win, 105).unwrap();
        assert_eq!(locks.active_count(), 1);
    }

    #[test]
    fn swarm_lifecycle_and_mission_control_snapshot() {
        let crew = sample_crew();
        let mut coord = SwarmCoordinator::new();

        // Unknown teammate fails cleanly in plan_from_command too.
        let bad_cmd = parse_command("/swarm @nope run tests");
        assert!(matches!(
            coord.plan_from_command(&bad_cmd, &crew, 1000),
            Err(SwarmError::Mention(MentionError::UnknownTeammate { .. }))
        ));

        // Valid /swarm run.
        let cmd = parse_command("/swarm @nova fetch docs and @atlas patch crates");
        let _run_id = coord.plan_from_command(&cmd, &crew, 1000).unwrap();
        assert_eq!(coord.tasks().len(), 2);
        let t1 = coord.tasks()[0].id.clone();
        let t2 = coord.tasks()[1].id.clone();

        coord.start_task(&t1, 1010).unwrap();
        coord.start_task(&t2, 1015).unwrap();
        coord
            .lock_manager_mut()
            .try_acquire("nova", LockTarget::input_field("local:ghost", "w1", "f1"), 1020)
            .unwrap();
        coord.update_halo_pos(&t1, 120.0, 240.0, true).unwrap();
        coord.request_confirm(&t2, "Delete stale branch?", 1030).unwrap();

        let snap = coord.snapshot(1100);
        assert_eq!(snap.total_tasks, 2);
        assert_eq!(snap.running_count, 1);
        assert_eq!(snap.waiting_confirm_count, 1);
        assert_eq!(snap.active_halos.len(), 1);
        assert_eq!(snap.lock_count, 1);

        // Steer, pause (releases lock), resume, complete.
        coord.steer_task(&t1, "focus on edition 2024", 1110).unwrap();
        coord.pause_task(&t1, 1120).unwrap();
        assert_eq!(coord.lock_manager().active_count(), 0);
        coord.resume_task(&t1, 1130).unwrap();
        coord.complete_task(&t1, Some("Docs gathered".into()), 1200).unwrap();

        // Takeover on waiting_confirm task transitions to Paused in Live mode.
        coord.takeover_task(&t2, 1210).unwrap();
        assert_eq!(coord.task(&t2).unwrap().state, AgentState::Paused);
        assert_eq!(coord.task(&t2).unwrap().mode, ControlMode::Live);

        // Double-Esc stop_all halts remaining active task.
        assert_eq!(coord.stop_all(1250), 1);
        assert_eq!(coord.task(&t2).unwrap().state, AgentState::Stopped);
        assert!(matches!(
            coord.resume_task(&t2, 1260),
            Err(SwarmError::InvalidTransition { .. })
        ));
    }

    #[test]
    fn megacook_and_ultrasweep_decomposition_and_bounds() {
        let crew = sample_crew();
        let mut coord = SwarmCoordinator::new();

        let mega = parse_command("/megacook ship release pipeline #cloud");
        coord.plan_from_command(&mega, &crew, 100).unwrap();
        assert_eq!(coord.tasks().len(), 4);
        assert_eq!(coord.tasks()[0].space.kind, SpaceKind::Cloud);

        let sweep = parse_command("/ultrasweep #gmail #slack #tab");
        coord.plan_from_command(&sweep, &crew, 200).unwrap();
        assert_eq!(coord.tasks().len(), 3);

        // Too few tasks rejected.
        let single = vec![TaskSpec {
            agent_id: "a".into(),
            teammate_name: "A".into(),
            role: "R".into(),
            title: "T".into(),
            instruction: "I".into(),
            space: SpaceId::local(ControlMode::Ghost),
            mode: ControlMode::Ghost,
        }];
        assert!(matches!(
            coord.create_run(SwarmKind::Swarm, "one", single, 300),
            Err(SwarmError::InvalidTaskCount { count: 1 })
        ));
    }
}
