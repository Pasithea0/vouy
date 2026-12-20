//! Framework-agnostic 3-Space Execution manager (`Local`, optional `Local VM` add-on,
//! and `InstaBox` / BYO `Cloud`) for Vouy Glide.

pub mod byo;
pub mod instabox;
pub mod manager;
pub mod router;
pub mod vm;

pub use byo::{
    ByoConnectionConfig, ByoProvider, ByoTemplate, all_byo_templates, byo_template,
    daemon_install_line, generate_daemon_token,
};
pub use instabox::{
    ConnectionRequest, CreateMachineSpec, FREE_AUTO_PAUSE_MINUTES, FREE_MAX_CONTINUOUS_MIN,
    FREE_MAX_EGRESS_GIB_MONTH, FREE_MAX_RAM_GIB, FREE_MAX_SNAPSHOTS, FREE_MAX_STORAGE_GIB,
    FREE_MAX_VCPU, FREE_MIN_CONTINUOUS_MIN, HttpRequestSpec, INSTABOX_API_BASE,
    INSTABOX_MACHINES_URL, InstaBoxAuth, InstaBoxClient, InstaBoxConfig, InstaBoxError,
};
pub use manager::{SpaceConfig, SpaceEntry, SpaceError, SpaceManager, SpaceStatus};
pub use router::{SpaceRoute, VmSpecHint, parse_vm_hint, route_space_hint};
pub use vm::{
    MAX_CPU_CORES, MAX_RAM_GIB, MAX_STORAGE_GIB, MIN_CPU_CORES, MIN_RAM_GIB, MIN_STORAGE_GIB,
    RuntimeInstallPlan, SharedFolder, VmHypervisor, VmInstance, VmInstanceState, VmRuntimeStatus,
    VmSnapshot, VmSpec, VmTemplate, VmValidationError, plan_runtime_install,
};

#[cfg(test)]
mod tests {
    use super::*;
    use glide_core::{ControlMode, SpaceId, SpaceKind};

    fn sample_vm_spec(name: &str) -> VmSpec {
        VmSpec {
            name: name.into(),
            template_id: "omarchy".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            hypervisor: VmHypervisor::Kvm,
            cpu_cores: 4,
            ram_gib: 8,
            storage_gib: 40,
            shared_folders: vec![SharedFolder {
                host_path: "/home/user/code".into(),
                guest_path: "/workspace".into(),
                read_only: false,
            }],
            image_url: None,
            image_sha256: None,
            daemon_bootstrap_cmd: Some("vouy-daemon --listen 127.0.0.1:7878".into()),
            auto_start: false,
        }
    }

    #[test]
    fn vm_spec_validation_enforces_bounds_and_host_compatibility() {
        let good = sample_vm_spec("omarchy-dev");
        assert!(good.validate().is_ok());
        assert!(good.validate_for_host("linux").is_ok());
        assert!(matches!(
            good.validate_for_host("windows"),
            Err(VmValidationError::IncompatibleHypervisor { .. })
        ));
        assert!(!good.spec_digest().is_empty());

        let mut bad_name = good.clone();
        bad_name.name = "../escape".into();
        assert!(matches!(bad_name.validate(), Err(VmValidationError::InvalidName(_))));

        let mut bad_cpu = good.clone();
        bad_cpu.cpu_cores = 0;
        assert!(matches!(bad_cpu.validate(), Err(VmValidationError::InvalidCpuCores { .. })));

        let mut bad_ram = good.clone();
        bad_ram.ram_gib = 1024;
        assert!(matches!(bad_ram.validate(), Err(VmValidationError::InvalidRamGib { .. })));

        let mut bad_disk = good.clone();
        bad_disk.storage_gib = 2;
        assert!(matches!(bad_disk.validate(), Err(VmValidationError::InvalidStorageGib { .. })));

        let mut bad_sha = good.clone();
        bad_sha.image_sha256 = Some("not-a-sha".into());
        assert!(matches!(bad_sha.validate(), Err(VmValidationError::InvalidImageSha256(_))));

        let mut bad_folder = good;
        bad_folder.shared_folders[0].guest_path = "/../secret".into();
        assert!(matches!(
            bad_folder.validate(),
            Err(VmValidationError::InvalidSharedFolder { .. })
        ));
    }

    #[test]
    fn hypervisor_detection_and_runtime_planner() {
        assert_eq!(
            VmHypervisor::detect_for_os("macos", "aarch64", &[]),
            vec![VmHypervisor::VirtualizationFramework]
        );
        assert_eq!(
            VmHypervisor::detect_for_os("windows", "x86_64", &["wsl.exe", "qemu-system-x86_64.exe"]),
            vec![VmHypervisor::Wsl2, VmHypervisor::QemuWhpx]
        );
        assert_eq!(
            VmHypervisor::detect_for_os("linux", "x86_64", &["/dev/kvm", "incus"]),
            vec![VmHypervisor::Kvm, VmHypervisor::Incus]
        );
        assert_eq!(
            VmHypervisor::primary_for_os("linux", "x86_64", &["incus"]),
            Some(VmHypervisor::Incus)
        );

        let plan = plan_runtime_install("windows", "x86_64", Some(VmHypervisor::Wsl2)).unwrap();
        assert!(plan.requires_reboot);
        assert!(!plan.commands.is_empty());
        assert!(plan_runtime_install("linux", "x86_64", Some(VmHypervisor::VirtualizationFramework)).is_none());
    }

    #[test]
    fn instabox_request_builders_and_free_tier_limits() {
        let client = InstaBoxClient::new(InstaBoxConfig::with_oauth("iboa_test_token_123"));
        assert_eq!(client.config.auth.redacted(), "iboa_***");

        let spec = CreateMachineSpec::default();
        let req = client.create_machine_request(&spec).unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, INSTABOX_MACHINES_URL);
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer iboa_test_token_123"));
        let body = req.body_json.unwrap();
        assert_eq!(body["resources"]["vcpu"], 4);
        assert_eq!(body["resources"]["ram_gib"], 8);
        assert_eq!(body["resources"]["storage_gib"], 20);
        assert_eq!(body["auto_pause_minutes"], 30);

        let conn_req = client
            .create_connection_request("m-123", &ConnectionRequest::default())
            .unwrap();
        assert_eq!(conn_req.method, "POST");
        assert_eq!(conn_req.url, "https://api.instabox.sh/v1/machines/m-123/connections");

        let snap_ok = client.create_snapshot_request("m-123", "clean-base", 4).unwrap();
        assert_eq!(snap_ok.url, "https://api.instabox.sh/v1/machines/m-123/snapshots");
        assert!(matches!(
            client.create_snapshot_request("m-123", "overflow", 5),
            Err(InstaBoxError::SnapshotLimitReached { current: 5, limit: 5 })
        ));

        let mut too_big = CreateMachineSpec::default();
        too_big.vcpu = 8;
        assert!(matches!(
            client.create_machine_request(&too_big),
            Err(InstaBoxError::FreeTierExceeded { field: "vcpu", got: 8, limit: 4 })
        ));

        let bad_auth = InstaBoxClient::new(InstaBoxConfig::with_api_key("wrong_prefix"));
        assert!(matches!(
            bad_auth.list_machines_request(),
            Err(InstaBoxError::InvalidAuth(_))
        ));

        let good_key = InstaBoxClient::new(InstaBoxConfig::with_api_key("ibk_valid_key"));
        let list_req = good_key.list_machines_request().unwrap();
        assert_eq!(list_req.method, "GET");
        assert_eq!(list_req.url, INSTABOX_MACHINES_URL);
        assert!(!good_key.connection_fingerprint("m-123", "n1").is_empty());
    }

    #[test]
    fn byo_templates_cover_all_providers_with_daemon_install_line() {
        let templates = all_byo_templates();
        assert_eq!(templates.len(), 8);
        for tpl in &templates {
            assert!(tpl.daemon_install_cmd.contains("vouy daemon") || tpl.daemon_install_cmd.contains("vouy-daemon"));
        }
        let tok = generate_daemon_token("hetzner-01", "seed-42");
        assert!(tok.starts_with("vdt_"));
        let line = daemon_install_line(ByoProvider::Docker, 9000, Some(&tok));
        assert!(line.contains("9000"));
        assert!(line.contains(&tok));
    }

    #[test]
    fn natural_language_space_router_handles_direct_and_ambiguous_prompts() {
        assert_eq!(
            route_space_hint("open notes on my pc"),
            SpaceRoute::Direct(SpaceId::local(ControlMode::Live))
        );
        assert_eq!(
            route_space_hint("organize files on my pc in the background"),
            SpaceRoute::Direct(SpaceId::local(ControlMode::Ghost))
        );
        assert_eq!(
            route_space_hint("build this repo in an omarchy vm with 4 cores and 8 gb ram"),
            SpaceRoute::Direct(SpaceId::vm("omarchy"))
        );
        let hint = parse_vm_hint("in an omarchy vm with 4 cores and 8 gb ram and 40 gb disk").unwrap();
        assert_eq!(hint.template_id, "omarchy");
        assert_eq!(hint.cpu_cores, Some(4));
        assert_eq!(hint.ram_gib, Some(8));
        assert_eq!(hint.storage_gib, Some(40));

        assert_eq!(
            route_space_hint("run the test suite in the cloud box"),
            SpaceRoute::Direct(SpaceId::cloud("instabox"))
        );
        assert!(matches!(
            route_space_hint("refactor auth and run migrations"),
            SpaceRoute::AskUser { .. }
        ));
        assert!(matches!(
            route_space_hint("run it on my pc and in the cloud box"),
            SpaceRoute::AskUser { .. }
        ));
    }

    #[test]
    fn space_manager_vm_lifecycle_and_switching() {
        let mut mgr = SpaceManager::new();
        assert_eq!(mgr.active_space().kind, SpaceKind::Local);
        assert!(!mgr.runtime_status().is_ready());

        mgr.create_vm(sample_vm_spec("omarchy"), 1000).unwrap();
        let cmds = mgr.start_vm("omarchy", 1100).unwrap();
        assert!(!cmds.is_empty());
        mgr.switch_space(SpaceId::vm("omarchy")).unwrap();
        assert_eq!(mgr.active_space(), &SpaceId::vm("omarchy"));

        let snap = mgr.snapshot_vm("omarchy", "before-upgrade", 1200).unwrap();
        assert_eq!(snap.label, "before-upgrade");
        mgr.pause_vm("omarchy", 1300).unwrap();
        mgr.clone_vm("omarchy", "omarchy-copy", 1400).unwrap();
        assert!(mgr.get_vm("omarchy-copy").is_some());

        mgr.delete_vm("omarchy").unwrap();
        assert_eq!(mgr.active_space().kind, SpaceKind::Local);

        mgr.register_instabox("instabox", InstaBoxConfig::with_api_key("ibk_demo")).unwrap();
        assert!(mgr.list_spaces().len() >= 3);
    }

    #[test]
    fn loads_declarative_vm_templates_from_repo() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vm-templates");
        let files = [
            "omarchy-arch.toml",
            "ubuntu-24.04.toml",
            "windows-11.toml",
            "macos-arm64.toml",
        ];
        for file in files {
            let content = std::fs::read_to_string(dir.join(file))
                .unwrap_or_else(|e| panic!("failed to read {file}: {e}"));
            let tpl = VmTemplate::from_toml(&content)
                .unwrap_or_else(|e| panic!("failed to parse {file}: {e}"));
            let hv = *tpl.hypervisors.first().expect("template must list a hypervisor");
            let spec = tpl.to_vm_spec(&tpl.id, hv);
            spec.validate_against_template(&tpl)
                .unwrap_or_else(|e| panic!("template {file} failed validation: {e}"));
        }
    }
}
