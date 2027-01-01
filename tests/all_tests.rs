#[path = "contracts/test_adapter_generation.rs"]
mod adapter_generation_contract;
#[path = "contracts/test_adapter_report.rs"]
mod adapter_report_contract;
#[path = "contracts/test_apm_export_output.rs"]
mod apm_export_output_contract;
#[path = "contracts/test_apm_lock_output.rs"]
mod apm_lock_output_contract;
#[path = "contracts/test_apm_marketplace_output.rs"]
mod apm_marketplace_output_contract;
#[path = "contracts/test_audit_output.rs"]
mod audit_output_contract;
#[path = "contracts/test_inspect_output.rs"]
mod inspect_output_contract;
mod integration;
#[path = "contracts/test_policy_output.rs"]
mod policy_output_contract;
mod real_world_skills;
mod security_repro;
#[path = "contracts/test_skill_list_output.rs"]
mod skill_list_output_contract;
#[path = "contracts/test_skill_test_output.rs"]
mod skill_test_output_contract;
mod unit;

#[path = "contracts/test_mcp_doctor.rs"]
mod mcp_doctor_contract;
#[path = "contracts/test_mcp_probe.rs"]
mod mcp_probe_contract;
#[path = "contracts/test_mcp_secret_mode.rs"]
mod mcp_secret_mode_contract;
