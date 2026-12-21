use std::collections::HashMap;

use super::*;
use crate::flags::SurveyScope;
use crate::platform::Platform;
use crate::test_support::{
    TestContext, make_lock_entry_with_checksum, save_lock_with_entry, versioned_skill_content,
};
use crate::types::{ArtifactKind, InstallScope, LockFile};

/// Install a skill directory on disk for the given platform/scope and return
/// its checksum so a lock entry can be made to match (or deliberately not).
fn install_skill(
    t: &TestContext,
    platform: Platform,
    skill: &str,
    version: &str,
    scope: InstallScope,
) -> std::path::PathBuf {
    let pv = t.paths.with_platform(platform);
    let dir = pv.install_dir(ArtifactKind::Skill, scope).unwrap();
    let skill_dir = dir.join(skill);
    t.fs.add_file(skill_dir.join("SKILL.md"), versioned_skill_content("A test skill", version));
    skill_dir
}

fn skill_checksum(t: &TestContext, skill_dir: &std::path::Path) -> String {
    crate::checksum::checksum_dir(skill_dir, &t.fs).unwrap()
}

/// Install a skill for `platform` and record a matching lock entry in that
/// platform's lock file, so the survey classifies it `tracked` for that tool.
fn track_skill(t: &TestContext, platform: Platform, skill: &str, version: &str) {
    let dir = install_skill(t, platform, skill, version, InstallScope::Global);
    let cs = skill_checksum(t, &dir);
    let entry =
        make_lock_entry_with_checksum(ArtifactKind::Skill, Some(version), "home", skill, &cs);
    let pv = t.paths.with_platform(platform);
    crate::lockfile::mutate(InstallScope::Global, &t.fs, &pv, |l| {
        l.packages.insert(skill.to_string(), entry);
    })
    .unwrap();
}

// --- is_problem ---

#[test]
fn is_problem_matrix() {
    let art = |state, diverged| DoctorArtifact {
        kind: ArtifactKind::Skill,
        name: "x".to_string(),
        scope: InstallScope::Global,
        state,
        version: None,
        versions: vec![],
        tools: vec![],
        source: None,
        source_checksum: None,
        locations: vec![],
        diverged,
    };
    assert!(
        !DoctorReport::is_problem(&art(ArtifactState::Tracked, false)),
        "clean tracked: ok"
    );
    assert!(
        DoctorReport::is_problem(&art(ArtifactState::Tracked, true)),
        "tracked+diverged: problem"
    );
    assert!(
        DoctorReport::is_problem(&art(ArtifactState::Orphaned, false)),
        "orphaned: problem"
    );
    assert!(
        DoctorReport::is_problem(&art(ArtifactState::Untracked, false)),
        "untracked: problem"
    );
    assert!(
        DoctorReport::is_problem(&art(ArtifactState::Drifted, false)),
        "drifted: problem"
    );
    // A consistent external artifact is fine; a diverged one is an anomaly
    // worth surfacing even though its owning tool (not cmx) must re-sync it.
    assert!(
        !DoctorReport::is_problem(&art(ArtifactState::External, false)),
        "consistent external: ok"
    );
    assert!(
        DoctorReport::is_problem(&art(ArtifactState::External, true)),
        "external+diverged: surfaced as a problem"
    );
}

// --- ArtifactState::label ---

#[test]
fn artifact_state_labels() {
    assert_eq!(ArtifactState::Tracked.label(), "tracked");
    assert_eq!(ArtifactState::Drifted.label(), "drifted");
    assert_eq!(ArtifactState::Orphaned.label(), "orphaned");
}

// --- counts across mixed states ---

#[test]
fn counts_tally_tracked_and_drifted() {
    let t = TestContext::new();
    // One tracked (checksum matches lock), one drifted (lock checksum stale).
    let tracked_dir = install_skill(&t, Platform::Claude, "ok", "1.0.0", InstallScope::Global);
    let cs = skill_checksum(&t, &tracked_dir);
    install_skill(&t, Platform::Claude, "edited", "1.0.0", InstallScope::Global);
    // Both entries in one lock: "ok" matches its on-disk checksum, "edited" does not.
    crate::lockfile::mutate(InstallScope::Global, &t.fs, &t.paths, |lock| {
        lock.packages.insert(
            "ok".to_string(),
            make_lock_entry_with_checksum(ArtifactKind::Skill, Some("1.0.0"), "home", "ok", &cs),
        );
        lock.packages.insert(
            "edited".to_string(),
            make_lock_entry_with_checksum(
                ArtifactKind::Skill,
                Some("1.0.0"),
                "home",
                "edited",
                "sha256:stale",
            ),
        );
    })
    .unwrap();

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let c = report.counts();
    assert_eq!(c.tracked, 1, "one tracked");
    assert_eq!(c.drifted, 1, "one drifted");
    assert_eq!(c.orphaned, 0);
}

// --- survey_scopes ---

#[test]
fn survey_scopes_global_only_by_default() {
    let t = TestContext::new();
    assert_eq!(
        survey_scopes(SurveyScope::GlobalOnly, &t.paths, &t.fs),
        vec![InstallScope::Global]
    );
}

#[test]
fn survey_scopes_includes_local_when_requested() {
    let t = TestContext::new();
    assert_eq!(
        survey_scopes(SurveyScope::GlobalAndLocal, &t.paths, &t.fs),
        vec![InstallScope::Global, InstallScope::Local]
    );
}

// --- build_locations ---

#[test]
fn build_locations_collapses_shared_agents_skills_cohort() {
    let t = TestContext::new();
    let ctx = t.ctx();
    let locations =
        build_locations(&ctx, &[InstallScope::Global], &crate::platform::Platform::ALL).unwrap();

    // The shared global .agents/skills directory must be a single location
    // attributed to every cohort platform.
    let shared = t.paths.home_dir.join(".agents").join("skills");
    let agg = locations.get(&shared).expect("shared .agents/skills location present");
    assert_eq!(agg.kind, ArtifactKind::Skill);
    for p in [
        Platform::Opencode,
        Platform::Codex,
        Platform::Pi,
        Platform::Crush,
        Platform::Zed,
        Platform::Openhands,
    ] {
        assert!(agg.platforms.contains(&p), "{p} should read shared .agents/skills");
    }
}

// --- end-to-end survey classification ---

#[test]
fn orphaned_skill_in_claude_dir_is_reported() {
    let t = TestContext::new();
    // A hand-authored skill in ~/.claude/skills with no lock entry anywhere.
    install_skill(&t, Platform::Claude, "my-skill", "1.0.0", InstallScope::Global);

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let row = report.rows.iter().find(|r| r.name == "my-skill").expect("skill surveyed");
    assert_eq!(row.state, ArtifactState::Orphaned);
    assert_eq!(row.version.as_deref(), Some("1.0.0"));
    assert!(report.has_issues(), "an orphan is an issue");
}

#[test]
fn untracked_when_on_disk_no_lock_but_source_provides_it() {
    let t = TestContext::new();
    // A registered source provides "vis-theory"...
    crate::test_support::setup_source_with_skill(
        &t.fs,
        &t.paths,
        "guidelines",
        "/sources/guidelines",
        "vis-theory",
        "1.0.0",
    );
    // ...and it's on disk with no lock entry (installed out-of-band).
    install_skill(&t, Platform::Claude, "vis-theory", "1.0.0", InstallScope::Global);

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let row = report.rows.iter().find(|r| r.name == "vis-theory").expect("surveyed");
    assert_eq!(
        row.state,
        ArtifactState::Untracked,
        "source-available + no lock → untracked, not orphaned"
    );
    assert_eq!(report.counts().untracked, 1);
    assert_eq!(report.counts().orphaned, 0);
    assert!(report.has_issues());
}

#[test]
fn survey_with_managed_set_ignores_unmanaged_platforms() {
    let t = TestContext::new();
    crate::test_support::setup_empty_sources(&t.fs, &t.paths);
    // A skill present only on Codex (shared .agents/skills), with no lock entry.
    install_skill(&t, Platform::Codex, "codex-only", "1.0.0", InstallScope::Global);
    // The user manages Claude only.
    let cfg = crate::types::CmxConfig {
        platforms: vec![Platform::Claude],
        ..Default::default()
    };
    crate::config::save_config(&cfg, &t.fs, &t.paths).unwrap();

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    assert!(
        report.rows.iter().all(|r| r.name != "codex-only"),
        "doctor must not survey platforms outside the managed set"
    );
}

#[test]
fn external_reclassifies_orphan_by_directory_rule() {
    let t = TestContext::new();
    crate::test_support::setup_empty_sources(&t.fs, &t.paths);
    // A stock skill from another tool, in the Claude skills dir.
    install_skill(&t, Platform::Claude, "stock-skill", "1.0.0", InstallScope::Global);
    // Declare that whole directory external (home_dir is /home/testuser).
    let cfg = crate::types::CmxConfig {
        external: vec!["~/.claude/skills".to_string()],
        ..Default::default()
    };
    crate::config::save_config(&cfg, &t.fs, &t.paths).unwrap();

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let row = report.rows.iter().find(|r| r.name == "stock-skill").expect("surveyed");
    assert_eq!(row.state, ArtifactState::External);
    assert_eq!(report.counts().external, 1);
    assert_eq!(report.counts().orphaned, 0);
    assert!(!report.has_issues(), "external artifacts are not issues");
}

#[test]
fn external_reclassifies_orphan_by_name_rule() {
    let t = TestContext::new();
    crate::test_support::setup_empty_sources(&t.fs, &t.paths);
    install_skill(&t, Platform::Claude, "apple", "1.0.0", InstallScope::Global);
    install_skill(&t, Platform::Claude, "mine", "1.0.0", InstallScope::Global);
    let cfg = crate::types::CmxConfig {
        external: vec!["apple".to_string()], // bare name
        ..Default::default()
    };
    crate::config::save_config(&cfg, &t.fs, &t.paths).unwrap();

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    assert_eq!(
        report.rows.iter().find(|r| r.name == "apple").unwrap().state,
        ArtifactState::External
    );
    assert_eq!(
        report.rows.iter().find(|r| r.name == "mine").unwrap().state,
        ArtifactState::Orphaned,
        "a non-matching orphan stays orphaned"
    );
}

#[test]
fn orphaned_only_when_no_source_provides_it() {
    let t = TestContext::new();
    // No source registered; a hand-authored skill on disk with no lock.
    crate::test_support::setup_empty_sources(&t.fs, &t.paths);
    install_skill(&t, Platform::Claude, "my-private", "1.0.0", InstallScope::Global);

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let row = report.rows.iter().find(|r| r.name == "my-private").expect("surveyed");
    assert_eq!(row.state, ArtifactState::Orphaned);
    assert_eq!(report.counts().untracked, 0);
    assert_eq!(report.counts().orphaned, 1);
}

#[test]
fn tracked_artifact_reports_its_lock_source() {
    let t = TestContext::new();
    // track_skill records provenance repo "home" in the lock entry.
    track_skill(&t, Platform::Claude, "mine", "1.0.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = report.artifacts.iter().find(|a| a.name == "mine").expect("grouped");
    assert_eq!(art.source.as_deref(), Some("home"), "source from the lock entry");
}

#[test]
fn orphan_has_no_source() {
    let t = TestContext::new();
    crate::test_support::setup_empty_sources(&t.fs, &t.paths);
    install_skill(&t, Platform::Claude, "loose", "1.0.0", InstallScope::Global);

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = report.artifacts.iter().find(|a| a.name == "loose").expect("grouped");
    assert!(art.source.is_none(), "an orphan has no source");
}

#[test]
fn tracked_skill_matches_lock_checksum() {
    let t = TestContext::new();
    let skill_dir = install_skill(&t, Platform::Claude, "tracked", "1.0.0", InstallScope::Global);
    let cs = skill_checksum(&t, &skill_dir);
    let entry =
        make_lock_entry_with_checksum(ArtifactKind::Skill, Some("1.0.0"), "home", "tracked", &cs);
    save_lock_with_entry(&t.fs, &t.paths, "tracked", entry, InstallScope::Global);

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let row = report.rows.iter().find(|r| r.name == "tracked").expect("skill surveyed");
    assert_eq!(row.state, ArtifactState::Tracked);
    assert!(!report.has_issues(), "a tracked artifact is not an issue");
}

#[test]
fn drifted_skill_has_lock_entry_but_mismatched_checksum() {
    let t = TestContext::new();
    install_skill(&t, Platform::Claude, "drifted", "1.0.0", InstallScope::Global);
    let entry = make_lock_entry_with_checksum(
        ArtifactKind::Skill,
        Some("1.0.0"),
        "home",
        "drifted",
        "sha256:stale_checksum_from_install_time",
    );
    save_lock_with_entry(&t.fs, &t.paths, "drifted", entry, InstallScope::Global);

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let row = report.rows.iter().find(|r| r.name == "drifted").expect("skill surveyed");
    assert_eq!(row.state, ArtifactState::Drifted);
    assert!(report.has_issues());
}

#[test]
fn missing_skill_in_lock_but_not_on_disk() {
    let t = TestContext::new();
    let entry = make_lock_entry_with_checksum(
        ArtifactKind::Skill,
        Some("1.0.0"),
        "home",
        "ghost",
        "sha256:whatever",
    );
    save_lock_with_entry(&t.fs, &t.paths, "ghost", entry, InstallScope::Global);

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    assert!(report.rows.is_empty(), "nothing on disk");
    let m = report
        .missing
        .iter()
        .find(|m| m.name == "ghost")
        .expect("missing entry reported");
    assert_eq!(m.kind, ArtifactKind::Skill);
    assert_eq!(m.platforms, vec![Platform::Claude]);
    assert!(report.has_issues());
}

#[test]
fn same_skill_in_two_tools_is_one_artifact_not_duplicated() {
    let t = TestContext::new();
    // Same skill, same version, tracked for claude (~/.claude/skills) and pi
    // (~/.agents/skills) — one logical artifact managed for both tools.
    track_skill(&t, Platform::Claude, "multi", "1.0.0");
    track_skill(&t, Platform::Pi, "multi", "1.0.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let arts: Vec<&DoctorArtifact> =
        report.artifacts.iter().filter(|a| a.name == "multi").collect();
    assert_eq!(arts.len(), 1, "one logical artifact, not two duplicates");
    assert_eq!(arts[0].state, ArtifactState::Tracked);
    assert!(!arts[0].diverged, "identical copies do not diverge");
    // Tools = the platforms cmx tracks it for (lockfile-backed), not every
    // cohort tool that merely reads .agents/skills.
    assert!(arts[0].tools.contains(&Platform::Claude));
    assert!(arts[0].tools.contains(&Platform::Pi));
    assert!(
        !arts[0].tools.contains(&Platform::Crush),
        "crush reads .agents/skills but isn't tracked for it — must not be listed"
    );
    // The raw per-location rows still exist (two locations) for adopt/detail.
    assert_eq!(report.rows.iter().filter(|r| r.name == "multi").count(), 2);
}

#[test]
fn same_skill_at_different_versions_is_diverged() {
    let t = TestContext::new();
    install_skill(&t, Platform::Claude, "skew", "1.0.0", InstallScope::Global);
    install_skill(&t, Platform::Pi, "skew", "2.0.0", InstallScope::Global);

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = report.artifacts.iter().find(|a| a.name == "skew").expect("grouped");
    assert!(art.diverged, "different versions across locations should diverge");
    assert!(art.version.is_none(), "no single agreed version");
    assert_eq!(report.counts().diverged, 1);
    assert!(report.has_issues(), "divergence is an issue");
}

#[test]
fn shared_cohort_skill_lists_only_tools_it_is_tracked_for() {
    let t = TestContext::new();
    // One skill in the shared ~/.agents/skills dir, tracked for pi and codex
    // (both wrote lock entries). It's one artifact whose Tools lists exactly
    // those two — not the other cohort tools that merely read the directory.
    track_skill(&t, Platform::Pi, "shared", "1.0.0");
    track_skill(&t, Platform::Codex, "shared", "1.0.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let arts: Vec<&DoctorArtifact> =
        report.artifacts.iter().filter(|a| a.name == "shared").collect();
    assert_eq!(arts.len(), 1, "shared dir reported once");
    assert!(!arts[0].diverged, "consistent copies don't diverge");
    assert!(arts[0].tools.contains(&Platform::Pi));
    assert!(arts[0].tools.contains(&Platform::Codex));
    assert!(
        !arts[0].tools.contains(&Platform::Crush) && !arts[0].tools.contains(&Platform::Zed),
        "cohort readers without a lock entry are not listed as tracked-for tools"
    );
}

#[test]
fn untracked_shared_skill_names_only_the_tools_seen_on_this_machine() {
    let t = TestContext::new();
    install_skill(&t, Platform::Pi, "stray", "1.0.0", InstallScope::Global);
    t.fs.add_file(t.paths.home_dir.join(".config/zed/settings.json"), "{}");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let row = report.rows.iter().find(|r| r.name == "stray").unwrap();
    assert_eq!(row.named_platforms, vec![Platform::Zed]);
}

#[test]
fn a_shared_copy_that_is_gone_is_reported_missing_once() {
    let t = TestContext::new();
    for platform in [Platform::Codex, Platform::Pi] {
        let entry =
            make_lock_entry_with_checksum(ArtifactKind::Skill, Some("1.0.0"), "home", "gone", "x");
        save_lock_with_entry(
            &t.fs,
            &t.paths.with_platform(platform),
            "gone",
            entry,
            InstallScope::Global,
        );
    }

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    assert_eq!(report.missing.len(), 1, "one copy, one row");
    assert_eq!(report.missing[0].platforms, vec![Platform::Codex, Platform::Pi]);
}

// --- agent version: artifact content first, lock entry as backup ---

/// Write an installed agent file for `platform` and record a matching lock
/// entry carrying `version`; returns nothing, the survey reads it back.
fn track_agent(t: &TestContext, platform: Platform, name: &str, content: &str, version: &str) {
    let pv = t.paths.with_platform(platform);
    let path = pv
        .require_installed_artifact_path(ArtifactKind::Agent, name, InstallScope::Global)
        .unwrap();
    t.fs.add_file(&path, content);
    let cs = crate::checksum::checksum_artifact(&path, ArtifactKind::Agent, &t.fs).unwrap();
    let entry =
        make_lock_entry_with_checksum(ArtifactKind::Agent, Some(version), "home", name, &cs);
    crate::lockfile::mutate(InstallScope::Global, &t.fs, &pv, |l| {
        l.packages.insert(name.to_string(), entry);
    })
    .unwrap();
}

#[test]
fn codex_agent_version_is_read_from_the_preserved_frontmatter_block() {
    let t = TestContext::new();
    let markdown =
        crate::test_support::metadata_versioned_agent_content("reviewer", "Reviews", "1.3.0");
    let codex_toml = cmx_core::agent::markdown_to_codex_toml(&markdown, "reviewer");
    assert!(
        codex_toml.contains("# ---\n"),
        "fixture carries a preserved block: {codex_toml}"
    );
    track_agent(&t, Platform::Claude, "reviewer", &markdown, "1.3.0");
    track_agent(&t, Platform::Codex, "reviewer", &codex_toml, "1.3.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = report.artifacts.iter().find(|a| a.name == "reviewer").expect("grouped");
    assert_eq!(art.state, ArtifactState::Tracked);
    assert_eq!(art.version.as_deref(), Some("1.3.0"), "markdown and TOML copies agree");
    assert_eq!(art.versions, vec!["1.3.0".to_string()], "no version skew between copies");
    let codex_row = report
        .rows
        .iter()
        .find(|r| r.name == "reviewer" && r.platforms.contains(&Platform::Codex))
        .expect("codex row");
    assert_eq!(codex_row.version.as_deref(), Some("1.3.0"), "read from the TOML itself");
}

#[test]
fn codex_agent_without_preserved_block_falls_back_to_the_lock_version() {
    // A Codex agent written by an older cmx: bare TOML, no `# ---` block. The
    // lock entry recorded the version at install time, so the survey still
    // knows it.
    let t = TestContext::new();
    let old_toml =
        "name = \"reviewer\"\ndescription = \"Reviews\"\ndeveloper_instructions = \"# reviewer\"\n";
    track_agent(&t, Platform::Codex, "reviewer", old_toml, "1.3.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = report.artifacts.iter().find(|a| a.name == "reviewer").expect("grouped");
    assert_eq!(art.state, ArtifactState::Tracked);
    assert!(!art.diverged);
    assert_eq!(art.version.as_deref(), Some("1.3.0"), "version comes from the lock entry");
    assert!(!report.has_issues(), "a tracked, versioned copy is not a problem");
}

// --- representation-aware divergence: Markdown vs generated Codex TOML ---

fn reviewer_markdown(version: &str) -> String {
    crate::test_support::metadata_versioned_agent_content("reviewer", "Reviews", version)
}

fn reviewer_artifact(report: &DoctorReport) -> &DoctorArtifact {
    report.artifacts.iter().find(|a| a.name == "reviewer").expect("grouped")
}

#[test]
fn codex_copy_that_is_the_projection_of_the_markdown_copy_is_not_diverged() {
    let t = TestContext::new();
    let markdown = reviewer_markdown("1.3.0");
    let codex_toml = cmx_core::agent::markdown_to_codex_toml(&markdown, "reviewer");
    track_agent(&t, Platform::Claude, "reviewer", &markdown, "1.3.0");
    track_agent(&t, Platform::Codex, "reviewer", &codex_toml, "1.3.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = reviewer_artifact(&report);
    assert_eq!(art.state, ArtifactState::Tracked);
    assert!(!art.diverged, "reformatting alone is never divergence");
    assert_eq!(report.counts().diverged, 0);
    assert!(!report.has_issues(), "one agent projected to two tools is the steady state");

    let codex_row = report
        .rows
        .iter()
        .find(|r| r.name == "reviewer" && r.platforms.contains(&Platform::Codex))
        .expect("codex row");
    assert_eq!(codex_row.representation, Representation::CodexToml);
    assert_eq!(codex_row.projected_codex_checksum, None);
    let claude_row = report
        .rows
        .iter()
        .find(|r| r.name == "reviewer" && r.platforms.contains(&Platform::Claude))
        .expect("claude row");
    assert_eq!(claude_row.representation, Representation::Portable);
    assert_eq!(
        claude_row.projected_codex_checksum.as_deref(),
        Some(codex_row.content_checksum.as_str()),
        "the Markdown copy's projection is exactly the Codex copy's bytes"
    );
}

#[test]
fn hand_edited_codex_copy_is_diverged() {
    let t = TestContext::new();
    let markdown = reviewer_markdown("1.3.0");
    let generated = cmx_core::agent::markdown_to_codex_toml(&markdown, "reviewer");
    let edited = generated.replace(
        "developer_instructions = \"# reviewer\"",
        "developer_instructions = \"# reviewer\\n\\nAlways be terse.\"",
    );
    assert_ne!(edited, generated, "the edit must actually change the TOML");
    track_agent(&t, Platform::Claude, "reviewer", &markdown, "1.3.0");
    track_agent(&t, Platform::Codex, "reviewer", &edited, "1.3.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = reviewer_artifact(&report);
    assert!(art.diverged, "a TOML that is not what cmx would generate has diverged");
    assert!(report.has_issues());
}

#[test]
fn older_cmx_bare_toml_beside_a_markdown_copy_is_diverged() {
    // A Codex agent written before the transform preserved the frontmatter:
    // no `# ---` block, so it is not what cmx would generate today.
    let t = TestContext::new();
    let markdown = reviewer_markdown("1.3.0");
    let old_toml =
        "name = \"reviewer\"\ndescription = \"Reviews\"\ndeveloper_instructions = \"# reviewer\"\n";
    track_agent(&t, Platform::Claude, "reviewer", &markdown, "1.3.0");
    track_agent(&t, Platform::Codex, "reviewer", old_toml, "1.3.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    assert!(reviewer_artifact(&report).diverged, "an older-format TOML needs a rewrite");
}

#[test]
fn codex_copy_generated_from_an_older_markdown_version_is_diverged() {
    let t = TestContext::new();
    let newer = reviewer_markdown("1.4.0");
    let stale_toml =
        cmx_core::agent::markdown_to_codex_toml(&reviewer_markdown("1.3.0"), "reviewer");
    track_agent(&t, Platform::Claude, "reviewer", &newer, "1.4.0");
    track_agent(&t, Platform::Codex, "reviewer", &stale_toml, "1.3.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = reviewer_artifact(&report);
    assert!(art.diverged, "the Codex copy lags the Markdown copy");
    assert_eq!(art.versions, vec!["1.3.0".to_string(), "1.4.0".to_string()]);
}

#[test]
fn codex_only_agent_is_not_diverged() {
    let t = TestContext::new();
    let codex_toml =
        cmx_core::agent::markdown_to_codex_toml(&reviewer_markdown("1.3.0"), "reviewer");
    track_agent(&t, Platform::Codex, "reviewer", &codex_toml, "1.3.0");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = reviewer_artifact(&report);
    assert!(!art.diverged, "a single copy has nothing to diverge from");
    assert!(!report.has_issues());
}

#[test]
fn two_markdown_copies_are_still_compared_by_bytes() {
    // Regression guard for the unchanged path: portable copies on two
    // Markdown agent platforms are diverged exactly when their bytes differ.
    let t = TestContext::new();
    track_agent(&t, Platform::Claude, "reviewer", &reviewer_markdown("1.3.0"), "1.3.0");
    track_agent(&t, Platform::Opencode, "reviewer", &reviewer_markdown("1.4.0"), "1.4.0");
    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    assert!(reviewer_artifact(&report).diverged, "different Markdown bytes diverge");

    let t = TestContext::new();
    track_agent(&t, Platform::Claude, "reviewer", &reviewer_markdown("1.3.0"), "1.3.0");
    track_agent(&t, Platform::Opencode, "reviewer", &reviewer_markdown("1.3.0"), "1.3.0");
    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    assert!(!reviewer_artifact(&report).diverged, "identical Markdown bytes do not");
}

#[test]
fn agent_installed_to_claude_and_codex_through_the_real_install_path_is_not_diverged() {
    // Round trip: the projection `classify` computes must be byte-for-byte
    // what `install` actually writes for Codex, or every Markdown+Codex pair
    // would be a false positive again.
    use crate::flags::Force;

    let t = TestContext::new();
    crate::test_support::setup_source_with_agent(
        &t.fs,
        &t.paths,
        "my-source",
        "/sources/my-source",
        "my-agent",
    );
    let result = crate::install::install_many(
        &["my-agent".to_string()],
        ArtifactKind::Agent,
        InstallScope::Global,
        Force::No,
        &[Platform::Claude, Platform::Codex],
        &t.ctx(),
    )
    .unwrap();
    assert!(result.failed.is_empty(), "install failures: {:?}", result.failed);
    assert_eq!(result.installed.len(), 2, "one install per target platform");

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let art = report.artifacts.iter().find(|a| a.name == "my-agent").expect("grouped");
    assert_eq!(art.state, ArtifactState::Tracked);
    assert!(art.tools.contains(&Platform::Claude) && art.tools.contains(&Platform::Codex));
    assert!(!art.diverged, "install's Codex TOML matches doctor's projection");
    assert!(!report.has_issues());
}

// --- divergence_details (pure, no gateway fakes needed) ---

/// Build a minimal `DoctorRow`. Callers override only the fields under test.
///
/// Shared across `doctor`'s submodule test suites (`aggregate`, `divergence`)
/// so each keeps a single fixture rather than duplicating it.
pub(crate) fn make_row(
    kind: ArtifactKind,
    name: &str,
    state: ArtifactState,
    checksum: &str,
) -> DoctorRow {
    DoctorRow {
        kind,
        name: name.to_string(),
        scope: InstallScope::Global,
        location: std::path::PathBuf::from("/home/testuser/.claude/skills"),
        platforms: vec![Platform::Claude],
        named_platforms: vec![Platform::Claude],
        tracked_for: vec![Platform::Claude],
        state,
        version: None,
        source: None,
        source_checksum: None,
        content_checksum: checksum.to_string(),
        representation: Representation::Portable,
        projected_codex_checksum: None,
    }
}

fn make_doctor_artifact(name: &str, diverged: bool) -> DoctorArtifact {
    DoctorArtifact {
        kind: ArtifactKind::Skill,
        name: name.to_string(),
        scope: InstallScope::Global,
        state: ArtifactState::External,
        version: None,
        versions: vec![],
        tools: vec![],
        source: None,
        source_checksum: None,
        locations: vec![],
        diverged,
    }
}

/// Build a synthetic row whose content checksum tracks its version — the common
/// case where a version bump reflects a content change. Tests needing two copies
/// that share a version but differ in content set `content_checksum` explicitly.
fn make_doctor_row(name: &str, loc: &str, ver: &str, state: ArtifactState) -> DoctorRow {
    DoctorRow {
        kind: ArtifactKind::Skill,
        name: name.to_string(),
        scope: InstallScope::Global,
        location: std::path::PathBuf::from(loc),
        platforms: vec![Platform::Claude],
        named_platforms: vec![Platform::Claude],
        tracked_for: vec![],
        state,
        version: Some(ver.to_string()),
        source: None,
        source_checksum: None,
        content_checksum: format!("sha256:{ver}"),
        representation: Representation::Portable,
        projected_codex_checksum: None,
    }
}

#[test]
fn divergence_details_empty_when_no_diverged_artifacts() {
    let art = make_doctor_artifact("clean", false);
    let shown = vec![&art];
    let result = divergence_details(&shown, &[]);
    assert!(result.is_empty());
}

#[test]
fn divergence_details_groups_rows_by_artifact() {
    let art = make_doctor_artifact("skew", true);
    let shown = vec![&art];
    let rows = vec![
        make_doctor_row("skew", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("skew", "/b/skills", "2.0.0", ArtifactState::Tracked),
    ];
    let result = divergence_details(&shown, &rows);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name, "skew");
    assert_eq!(result[0].members.len(), 2);
    assert!(!result[0].states_differ);
}

#[test]
fn divergence_details_states_differ_flag() {
    let art = make_doctor_artifact("mixed", true);
    let shown = vec![&art];
    let rows = vec![
        make_doctor_row("mixed", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("mixed", "/b/skills", "1.0.0", ArtifactState::Drifted),
    ];
    let result = divergence_details(&shown, &rows);
    assert_eq!(result.len(), 1);
    assert!(result[0].states_differ, "copies differ in state");
}

#[test]
fn divergence_details_members_sorted_by_location() {
    let art = make_doctor_artifact("sorted", true);
    let shown = vec![&art];
    let rows = vec![
        make_doctor_row("sorted", "/z/skills", "1.0.0", ArtifactState::External),
        make_doctor_row("sorted", "/a/skills", "2.0.0", ArtifactState::External),
    ];
    let result = divergence_details(&shown, &rows);
    assert_eq!(result[0].members[0].location, std::path::PathBuf::from("/a/skills"));
    assert_eq!(result[0].members[1].location, std::path::PathBuf::from("/z/skills"));
}

#[test]
fn empty_system_has_no_issues() {
    let t = TestContext::new();
    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    assert!(report.rows.is_empty());
    assert!(report.missing.is_empty());
    assert!(!report.has_issues());
    assert_eq!(report.counts(), StateCounts::default());
}

#[test]
fn counts_tally_each_state() {
    let t = TestContext::new();
    install_skill(&t, Platform::Claude, "orphan-a", "1.0.0", InstallScope::Global);
    install_skill(&t, Platform::Claude, "orphan-b", "1.0.0", InstallScope::Global);
    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
    let c = report.counts();
    assert_eq!(c.orphaned, 2);
    assert_eq!(c.tracked, 0);
    assert_eq!(c.drifted, 0);
}

// --- state_severity ---

#[test]
fn state_severity_exact_values() {
    assert_eq!(state_severity(ArtifactState::Drifted), 4);
    assert_eq!(state_severity(ArtifactState::Orphaned), 3);
    assert_eq!(state_severity(ArtifactState::Untracked), 2);
    assert_eq!(state_severity(ArtifactState::External), 1);
    assert_eq!(state_severity(ArtifactState::Tracked), 0);
}

#[test]
fn state_severity_ordering() {
    assert!(state_severity(ArtifactState::Drifted) > state_severity(ArtifactState::Orphaned));
    assert!(state_severity(ArtifactState::Orphaned) > state_severity(ArtifactState::Untracked));
    assert!(state_severity(ArtifactState::Untracked) > state_severity(ArtifactState::External));
    assert!(state_severity(ArtifactState::External) > state_severity(ArtifactState::Tracked));
}

// --- group_rows ---

#[test]
fn group_rows_same_key_collapses() {
    let rows = vec![
        make_doctor_row("skill", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("skill", "/b/skills", "1.0.0", ArtifactState::Tracked),
    ];
    let arts = group_rows(&rows);
    assert_eq!(arts.len(), 1, "two rows with the same (kind, name, scope) collapse to one");
}

#[test]
fn group_rows_different_names_stay_separate() {
    let rows = vec![
        make_doctor_row("alpha", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("beta", "/a/skills", "1.0.0", ArtifactState::Tracked),
    ];
    let arts = group_rows(&rows);
    assert_eq!(arts.len(), 2, "different names produce separate artifacts");
}

#[test]
fn group_rows_not_diverged_when_only_tracking_state_differs() {
    // Byte-identical copies that merely differ in tracking state (tracked for one
    // tool, untracked for another) are NOT diverged — the content agrees. This is
    // the false positive that content-based detection fixes.
    let mut a = make_doctor_row("skill", "/a/skills", "1.0.0", ArtifactState::Tracked);
    let mut b = make_doctor_row("skill", "/b/skills", "1.0.0", ArtifactState::Untracked);
    a.content_checksum = "sha256:same".to_string();
    b.content_checksum = "sha256:same".to_string();
    let arts = group_rows(&[a, b]);
    assert!(!arts[0].diverged, "identical content, differing state → not diverged");
}

#[test]
fn group_rows_diverged_when_content_differs_at_same_version() {
    // Two copies sharing a version (here, both unbumped at 1.0.0) but with
    // different bytes ARE diverged — the false negative the old state/version
    // heuristic missed for edited-but-unversioned skills.
    let mut a = make_doctor_row("skill", "/a/skills", "1.0.0", ArtifactState::Orphaned);
    let mut b = make_doctor_row("skill", "/b/skills", "1.0.0", ArtifactState::Orphaned);
    a.content_checksum = "sha256:aaa".to_string();
    b.content_checksum = "sha256:bbb".to_string();
    let arts = group_rows(&[a, b]);
    assert!(arts[0].diverged, "same version, different content → diverged");
}

#[test]
fn group_rows_diverged_when_versions_differ() {
    // A version bump reflects a content change (distinct checksums), so copies at
    // different versions diverge.
    let rows = vec![
        make_doctor_row("skill", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("skill", "/b/skills", "2.0.0", ArtifactState::Tracked),
    ];
    let arts = group_rows(&rows);
    assert!(arts[0].diverged, "different versions imply different content → diverged");
}

#[test]
fn group_rows_not_diverged_when_copies_agree() {
    let rows = vec![
        make_doctor_row("skill", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("skill", "/b/skills", "1.0.0", ArtifactState::Tracked),
    ];
    let arts = group_rows(&rows);
    assert!(!arts[0].diverged, "same state and version → not diverged");
}

#[test]
fn group_rows_state_is_max_severity() {
    let rows = vec![
        make_doctor_row("skill", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("skill", "/b/skills", "1.0.0", ArtifactState::Drifted),
    ];
    let arts = group_rows(&rows);
    assert_eq!(arts[0].state, ArtifactState::Drifted, "most-actionable state wins");
}

#[test]
fn group_rows_version_none_when_copies_disagree() {
    let rows = vec![
        make_doctor_row("skill", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("skill", "/b/skills", "2.0.0", ArtifactState::Tracked),
    ];
    let arts = group_rows(&rows);
    assert!(arts[0].version.is_none(), "disagreeing versions → no single version");
    let mut vs = arts[0].versions.clone();
    vs.sort();
    assert_eq!(vs, vec!["1.0.0", "2.0.0"], "distinct versions listed");
}

#[test]
fn group_rows_version_some_when_all_agree() {
    let rows = vec![
        make_doctor_row("skill", "/a/skills", "1.0.0", ArtifactState::Tracked),
        make_doctor_row("skill", "/b/skills", "1.0.0", ArtifactState::Tracked),
    ];
    let arts = group_rows(&rows);
    assert_eq!(arts[0].version.as_deref(), Some("1.0.0"), "agreed version is surfaced");
}

#[test]
fn group_rows_tools_is_union_of_tracked_for() {
    let rows = vec![
        DoctorRow {
            kind: ArtifactKind::Skill,
            name: "skill".to_string(),
            scope: InstallScope::Global,
            location: std::path::PathBuf::from("/a"),
            platforms: vec![Platform::Claude],
            named_platforms: vec![Platform::Claude],
            tracked_for: vec![Platform::Claude],
            state: ArtifactState::Tracked,
            version: Some("1.0.0".to_string()),
            source: None,
            source_checksum: None,
            content_checksum: "sha256:1.0.0".to_string(),
            representation: Representation::Portable,
            projected_codex_checksum: None,
        },
        DoctorRow {
            kind: ArtifactKind::Skill,
            name: "skill".to_string(),
            scope: InstallScope::Global,
            location: std::path::PathBuf::from("/b"),
            platforms: vec![Platform::Pi],
            named_platforms: vec![Platform::Pi],
            tracked_for: vec![Platform::Pi],
            state: ArtifactState::Tracked,
            version: Some("1.0.0".to_string()),
            source: None,
            source_checksum: None,
            content_checksum: "sha256:1.0.0".to_string(),
            representation: Representation::Portable,
            projected_codex_checksum: None,
        },
    ];
    let arts = group_rows(&rows);
    assert!(arts[0].tools.contains(&Platform::Claude), "claude tracked → in tools");
    assert!(arts[0].tools.contains(&Platform::Pi), "pi tracked → in tools");
}

#[test]
fn group_rows_source_joins_distinct_provenance() {
    let rows = vec![
        DoctorRow {
            kind: ArtifactKind::Skill,
            name: "skill".to_string(),
            scope: InstallScope::Global,
            location: std::path::PathBuf::from("/a"),
            platforms: vec![Platform::Claude],
            named_platforms: vec![Platform::Claude],
            tracked_for: vec![],
            state: ArtifactState::Tracked,
            version: Some("1.0.0".to_string()),
            source: Some("repo-a".to_string()),
            source_checksum: None,
            content_checksum: "sha256:1.0.0".to_string(),
            representation: Representation::Portable,
            projected_codex_checksum: None,
        },
        DoctorRow {
            kind: ArtifactKind::Skill,
            name: "skill".to_string(),
            scope: InstallScope::Global,
            location: std::path::PathBuf::from("/b"),
            platforms: vec![Platform::Pi],
            named_platforms: vec![Platform::Pi],
            tracked_for: vec![],
            state: ArtifactState::Tracked,
            version: Some("1.0.0".to_string()),
            source: Some("repo-b".to_string()),
            source_checksum: None,
            content_checksum: "sha256:1.0.0".to_string(),
            representation: Representation::Portable,
            projected_codex_checksum: None,
        },
    ];
    let arts = group_rows(&rows);
    let src = arts[0].source.as_deref().expect("distinct sources joined");
    assert!(src.contains("repo-a") && src.contains("repo-b"), "both repos appear: {src}");
}

#[test]
fn group_rows_source_none_when_no_sources_present() {
    let rows = vec![make_doctor_row(
        "skill",
        "/a",
        "1.0.0",
        ArtifactState::Orphaned,
    )];
    let arts = group_rows(&rows);
    assert!(arts[0].source.is_none(), "orphaned row with no source → None");
}

// --- source_of ---

fn lock_with_entry(name: &str, repo: &str) -> LockFile {
    use crate::types::{LockEntry, LockSource};
    use std::collections::BTreeMap;
    let entry = LockEntry {
        artifact_type: ArtifactKind::Skill,
        version: None,
        installed_at: "2024-01-01T00:00:00Z".to_string(),
        source: LockSource {
            repo: repo.to_string(),
            path: name.to_string(),
        },
        source_checksum: "sha256:abc".to_string(),
        installed_checksum: "sha256:abc".to_string(),
    };
    let mut packages = BTreeMap::new();
    packages.insert(name.to_string(), entry);
    LockFile {
        version: 1,
        packages,
    }
}

fn skill_agg() -> LocationAgg {
    LocationAgg {
        kind: ArtifactKind::Skill,
        scope: InstallScope::Global,
        platforms: vec![Platform::Claude],
    }
}

#[test]
fn source_of_tracked_returns_lock_repo() {
    let agg = skill_agg();
    let mut locks = HashMap::new();
    locks.insert(
        (Platform::Claude, InstallScope::Global),
        lock_with_entry("my-skill", "guidelines"),
    );
    let available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();
    let result = source_of("my-skill", &agg, ArtifactState::Tracked, &locks, &available);
    assert_eq!(result.as_deref(), Some("guidelines"));
}

#[test]
fn source_of_drifted_returns_lock_repo() {
    let agg = skill_agg();
    let mut locks = HashMap::new();
    locks.insert((Platform::Claude, InstallScope::Global), lock_with_entry("my-skill", "my-repo"));
    let available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();
    let result = source_of("my-skill", &agg, ArtifactState::Drifted, &locks, &available);
    assert_eq!(result.as_deref(), Some("my-repo"));
}

#[test]
fn source_of_untracked_returns_providing_source() {
    let agg = skill_agg();
    let locks: HashMap<(Platform, InstallScope), LockFile> = HashMap::new();
    let mut available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();
    available.insert((ArtifactKind::Skill, "loose".to_string()), vec!["community".to_string()]);
    let result = source_of("loose", &agg, ArtifactState::Untracked, &locks, &available);
    assert_eq!(result.as_deref(), Some("community"));
}

#[test]
fn source_of_orphaned_returns_none() {
    let agg = skill_agg();
    let locks: HashMap<(Platform, InstallScope), LockFile> = HashMap::new();
    let available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();
    let result = source_of("hand-authored", &agg, ArtifactState::Orphaned, &locks, &available);
    assert!(result.is_none());
}

#[test]
fn source_of_external_returns_none() {
    let agg = skill_agg();
    let locks: HashMap<(Platform, InstallScope), LockFile> = HashMap::new();
    let available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();
    let result = source_of("ext-tool", &agg, ArtifactState::External, &locks, &available);
    assert!(result.is_none());
}

// --- classify_installed ---
//
// Direct unit tests for the pure classification decision. `build_rows` and
// `available_in_sources` are I/O-orchestrating shell functions and are
// intentionally covered via the end-to-end `survey()` tests above rather than
// in isolation.

#[test]
fn classify_installed_tracked_when_checksum_matches_lock() {
    let agg = skill_agg();
    let mut locks = HashMap::new();
    locks.insert((Platform::Claude, InstallScope::Global), lock_with_entry("my-skill", "home"));
    let available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();

    let state = classify_installed("my-skill", &agg, "sha256:abc", &locks, &available);
    assert_eq!(state, ArtifactState::Tracked);
}

#[test]
fn classify_installed_drifted_when_checksum_mismatches_lock() {
    let agg = skill_agg();
    let mut locks = HashMap::new();
    locks.insert((Platform::Claude, InstallScope::Global), lock_with_entry("my-skill", "home"));
    let available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();

    // "sha256:abc" is what's in the lock; passing a different hash means the
    // artifact was edited after install.
    let state = classify_installed("my-skill", &agg, "sha256:edited", &locks, &available);
    assert_eq!(state, ArtifactState::Drifted);
}

#[test]
fn classify_installed_untracked_when_no_lock_but_source_provides_it() {
    let agg = skill_agg();
    let locks: HashMap<(Platform, InstallScope), LockFile> = HashMap::new();
    let mut available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();
    available.insert(
        (ArtifactKind::Skill, "community-skill".to_string()),
        vec!["community".to_string()],
    );

    let state = classify_installed("community-skill", &agg, "sha256:xyz", &locks, &available);
    assert_eq!(state, ArtifactState::Untracked);
}

#[test]
fn classify_installed_orphaned_when_no_lock_and_no_source() {
    let agg = skill_agg();
    let locks: HashMap<(Platform, InstallScope), LockFile> = HashMap::new();
    let available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();

    let state = classify_installed("hand-authored", &agg, "sha256:xyz", &locks, &available);
    assert_eq!(state, ArtifactState::Orphaned);
}

#[test]
fn classify_installed_tracked_wins_when_any_platform_matches() {
    // Two platforms: Pi has a stale lock entry, Claude has a matching one.
    // Tracked must win as soon as any platform's checksum agrees.
    let agg = LocationAgg {
        kind: ArtifactKind::Skill,
        scope: InstallScope::Global,
        platforms: vec![Platform::Pi, Platform::Claude],
    };

    let mut pi_lock = lock_with_entry("shared", "home");
    // Overwrite the installed_checksum to be stale for Pi.
    pi_lock.packages.get_mut("shared").unwrap().installed_checksum = "sha256:stale".to_string();

    let claude_lock = lock_with_entry("shared", "home"); // still has "sha256:abc"

    let mut locks = HashMap::new();
    locks.insert((Platform::Pi, InstallScope::Global), pi_lock);
    locks.insert((Platform::Claude, InstallScope::Global), claude_lock);
    let available: HashMap<(ArtifactKind, String), Vec<String>> = HashMap::new();

    // Content checksum matches the Claude lock entry → Tracked, not Drifted.
    let state = classify_installed("shared", &agg, "sha256:abc", &locks, &available);
    assert_eq!(state, ArtifactState::Tracked, "tracked wins when any platform matches");
}

// --- collect_missing ---

#[test]
fn collect_missing_reports_lock_entry_with_no_on_disk_artifact() {
    let t = TestContext::new();
    // Write a lock entry for "ghost" but never install it on disk.
    let entry = make_lock_entry_with_checksum(
        ArtifactKind::Skill,
        Some("1.0.0"),
        "home",
        "ghost",
        "sha256:whatever",
    );
    save_lock_with_entry(&t.fs, &t.paths, "ghost", entry, InstallScope::Global);

    // Load the lock directly to pass to collect_missing.
    let pv = t.paths.with_platform(Platform::Claude);
    let lock = crate::lockfile::load(InstallScope::Global, &t.fs, &pv).unwrap();
    let mut locks = HashMap::new();
    locks.insert((Platform::Claude, InstallScope::Global), lock);

    let missing = collect_missing(&locks, &t.ctx());
    let m = missing.iter().find(|r| r.name == "ghost").expect("ghost reported as missing");
    assert_eq!(m.kind, ArtifactKind::Skill);
    assert_eq!(m.platforms, vec![Platform::Claude]);
    assert_eq!(m.scope, InstallScope::Global);
}

#[test]
fn collect_missing_does_not_report_artifact_present_on_disk() {
    let t = TestContext::new();
    // Install the skill on disk first, then record a lock entry for it.
    let skill_dir = install_skill(&t, Platform::Claude, "present", "1.0.0", InstallScope::Global);
    let cs = skill_checksum(&t, &skill_dir);
    let entry =
        make_lock_entry_with_checksum(ArtifactKind::Skill, Some("1.0.0"), "home", "present", &cs);
    save_lock_with_entry(&t.fs, &t.paths, "present", entry, InstallScope::Global);

    let pv = t.paths.with_platform(Platform::Claude);
    let lock = crate::lockfile::load(InstallScope::Global, &t.fs, &pv).unwrap();
    let mut locks = HashMap::new();
    locks.insert((Platform::Claude, InstallScope::Global), lock);

    let missing = collect_missing(&locks, &t.ctx());
    assert!(
        missing.iter().all(|r| r.name != "present"),
        "an artifact installed on disk must not appear in missing"
    );
}

#[test]
fn collect_missing_mixed_one_present_one_missing() {
    let t = TestContext::new();
    // "here" is on disk; "gone" is not.
    let skill_dir = install_skill(&t, Platform::Claude, "here", "1.0.0", InstallScope::Global);
    let cs = skill_checksum(&t, &skill_dir);

    crate::lockfile::mutate(InstallScope::Global, &t.fs, &t.paths, |l| {
        l.packages.insert(
            "here".to_string(),
            make_lock_entry_with_checksum(ArtifactKind::Skill, Some("1.0.0"), "home", "here", &cs),
        );
        l.packages.insert(
            "gone".to_string(),
            make_lock_entry_with_checksum(
                ArtifactKind::Skill,
                Some("1.0.0"),
                "home",
                "gone",
                "sha256:whatever",
            ),
        );
    })
    .unwrap();

    let pv = t.paths.with_platform(Platform::Claude);
    let lock = crate::lockfile::load(InstallScope::Global, &t.fs, &pv).unwrap();
    let mut locks = HashMap::new();
    locks.insert((Platform::Claude, InstallScope::Global), lock);

    let missing = collect_missing(&locks, &t.ctx());
    assert_eq!(missing.len(), 1, "only the absent artifact is missing");
    assert_eq!(missing[0].name, "gone");
}

// --- read_installed_content ---

#[test]
fn read_installed_content_reads_a_skills_skill_md() {
    let t = TestContext::new();
    let pv = t.paths.with_platform(Platform::Claude);
    let skill_dir = pv.install_dir(ArtifactKind::Skill, InstallScope::Global).unwrap();
    let dir = skill_dir.join("versioned-skill");
    let content = versioned_skill_content("A skill", "2.3.4");
    t.fs.add_file(dir.join("SKILL.md"), content.as_str());

    let read = read_installed_content(ArtifactKind::Skill, &dir, &t.ctx());
    assert_eq!(read.as_deref(), Some(content.as_str()));
}

#[test]
fn read_installed_content_reads_an_agent_file_itself() {
    let t = TestContext::new();
    let pv = t.paths.with_platform(Platform::Claude);
    let path = pv
        .require_installed_artifact_path(ArtifactKind::Agent, "reviewer", InstallScope::Global)
        .unwrap();
    let content = crate::test_support::agent_content("reviewer", "Reviews");
    t.fs.add_file(&path, content.as_str());

    let read = read_installed_content(ArtifactKind::Agent, &path, &t.ctx());
    assert_eq!(read.as_deref(), Some(content.as_str()));
}

#[test]
fn read_installed_content_returns_none_when_file_absent() {
    let t = TestContext::new();
    let nonexistent = std::path::PathBuf::from("/home/testuser/.claude/skills/missing-skill");
    let read = read_installed_content(ArtifactKind::Skill, &nonexistent, &t.ctx());
    assert!(read.is_none(), "nonexistent path → None");
}

// --- set-consistency (Phase 3, end-to-end via survey) ---

mod set_consistency_survey {
    use super::*;
    use crate::config;
    use crate::types::{SetDef, SetMember, SetState};

    fn seed_set(t: &TestContext, name: &str, state: SetState, members: Vec<SetMember>) {
        config::mutate_sets(
            InstallScope::Global,
            &t.fs,
            &t.paths,
            |sets| -> crate::error::Result<()> {
                sets.sets.insert(
                    name.to_string(),
                    SetDef {
                        description: None,
                        state,
                        members,
                    },
                );
                Ok(())
            },
        )
        .unwrap();
    }

    fn agent_member(name: &str) -> SetMember {
        SetMember {
            kind: ArtifactKind::Agent,
            name: name.to_string(),
            source: Some("guidelines".to_string()),
        }
    }

    #[test]
    fn survey_flags_active_set_with_missing_member() {
        let t = TestContext::new();
        seed_set(&t, "rust-work", SetState::Active, vec![agent_member("rust-craftsperson")]);

        let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
        assert_eq!(report.set_inconsistencies.len(), 1);
        assert_eq!(report.set_inconsistencies[0].set_name, "rust-work");
        assert!(report.has_issues());
        assert_eq!(report.counts().set_inconsistent, 1);
    }

    #[test]
    fn survey_flags_inactive_set_member_still_installed() {
        let t = TestContext::new();
        crate::test_support::install_agent_on_disk(
            &t.fs,
            &t.paths,
            "rust-craftsperson",
            &crate::test_support::agent_content("rust-craftsperson", "desc"),
            InstallScope::Global,
        );
        seed_set(&t, "rust-work", SetState::Inactive, vec![agent_member("rust-craftsperson")]);

        let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
        assert_eq!(report.set_inconsistencies.len(), 1);
        assert!(report.has_issues());
    }

    #[test]
    fn survey_does_not_flag_inactive_member_held_by_active_set() {
        let t = TestContext::new();
        crate::test_support::install_agent_on_disk(
            &t.fs,
            &t.paths,
            "rust-craftsperson",
            &crate::test_support::agent_content("rust-craftsperson", "desc"),
            InstallScope::Global,
        );
        seed_set(&t, "blog", SetState::Inactive, vec![agent_member("rust-craftsperson")]);
        seed_set(&t, "rust-work", SetState::Active, vec![agent_member("rust-craftsperson")]);

        let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
        assert!(
            report.set_inconsistencies.is_empty(),
            "member held by an active set must not be flagged: {:?}",
            report.set_inconsistencies
        );
    }

    #[test]
    fn survey_clean_when_active_set_fully_installed() {
        let t = TestContext::new();
        crate::test_support::install_agent_on_disk(
            &t.fs,
            &t.paths,
            "rust-craftsperson",
            &crate::test_support::agent_content("rust-craftsperson", "desc"),
            InstallScope::Global,
        );
        seed_set(&t, "rust-work", SetState::Active, vec![agent_member("rust-craftsperson")]);

        let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();
        assert!(
            report.set_inconsistencies.is_empty(),
            "member installed and claimed by its own active set: {:?}",
            report.set_inconsistencies
        );
    }
}

#[test]
fn leftovers_of_an_interrupted_install_are_not_reported_as_artifacts() {
    let t = TestContext::new();
    let dir = |kind| t.paths.install_dir(kind, InstallScope::Global).unwrap();
    for suffix in ["cmx-new", "cmx-old"] {
        t.fs.add_file(
            dir(ArtifactKind::Skill).join(format!(".foo.{suffix}/SKILL.md")),
            "---\nname: foo\ndescription: x\n---\n",
        );
        t.fs.add_file(
            dir(ArtifactKind::Agent).join(format!(".foo.md.{suffix}")),
            "---\nname: foo\ndescription: x\n---\n",
        );
    }

    let report = survey(SurveyScope::GlobalOnly, &t.ctx()).unwrap();

    assert!(report.rows.is_empty(), "{:?}", report.rows);
}
