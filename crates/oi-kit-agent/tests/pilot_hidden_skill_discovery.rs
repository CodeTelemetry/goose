//! Grader pilot overlay (test-only) for aaif-goose/goose#13853 / PR #13992.
//! Independent fixture: identical assertions run against the pre-fix baseline
//! and the PR head.

use std::fs;
use std::path::Path;

use oi_kit_agent::skills::{discover_skills, SkillRoot};

fn root(path: &Path) -> SkillRoot {
    SkillRoot {
        path: path.to_path_buf(),
        global: false,
        writable: true,
        preserve_path: false,
    }
}

fn write_skill(dir: &Path, name: &str) -> anyhow::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: pilot fixture\n---\nBody of {name}"),
    )?;
    Ok(())
}

fn sorted_names(root_path: &Path) -> Vec<String> {
    let mut names: Vec<String> = discover_skills([root(root_path)])
        .into_iter()
        .map(|skill| skill.name)
        .collect();
    names.sort();
    names
}

#[test]
fn pilot_trash_and_staging_skills_are_not_discovered() -> anyhow::Result<()> {
    let fixture = tempfile::tempdir()?;
    let skills = fixture.path().join(".agents/skills");
    write_skill(&skills.join("alpha"), "alpha")?;
    write_skill(&skills.join("group/beta"), "beta")?;
    write_skill(&skills.join(".trash/gamma"), "gamma")?;
    write_skill(&skills.join(".staging/delta"), "delta")?;
    write_skill(&skills.join("group/.cache/epsilon"), "epsilon")?;

    assert_eq!(sorted_names(&skills), ["alpha", "beta"]);
    Ok(())
}

#[test]
fn pilot_hidden_support_files_inside_a_visible_skill_are_kept() -> anyhow::Result<()> {
    let fixture = tempfile::tempdir()?;
    let skills = fixture.path().join("skills");
    let beta = skills.join("group/beta");
    write_skill(&beta, "beta")?;
    fs::create_dir_all(beta.join(".assets"))?;
    fs::create_dir_all(beta.join("docs"))?;
    fs::write(beta.join(".assets/diagram.txt"), "diagram")?;
    fs::write(beta.join("docs/guide.md"), "guide")?;

    let discovered = discover_skills([root(&skills)]);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name, "beta");
    let mut support = discovered[0].supporting_files.clone();
    support.sort();
    let mut expected = vec![
        beta.join(".assets/diagram.txt")
            .canonicalize()?
            .to_string_lossy()
            .into_owned(),
        beta.join("docs/guide.md")
            .canonicalize()?
            .to_string_lossy()
            .into_owned(),
    ];
    expected.sort();
    assert_eq!(support, expected);
    Ok(())
}

#[cfg(unix)]
#[test]
fn pilot_symlinks_into_hidden_dirs_are_skipped_but_visible_links_kept() -> anyhow::Result<()> {
    use std::os::unix::fs::symlink;

    let fixture = tempfile::tempdir()?;
    let skills = fixture.path().join("skills");
    write_skill(&skills.join("alpha"), "alpha")?;
    write_skill(&skills.join(".staging/delta"), "delta")?;
    let outside = fixture.path().join("shared/zeta");
    write_skill(&outside, "zeta")?;
    symlink(skills.join(".staging/delta"), skills.join("link-hidden"))?;
    symlink(&outside, skills.join("link-visible"))?;

    assert_eq!(sorted_names(&skills), ["alpha", "zeta"]);
    Ok(())
}
