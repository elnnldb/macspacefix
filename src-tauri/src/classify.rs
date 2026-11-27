use std::fs;
use std::path::Path;

use crate::model::Category;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Class {
    pub category: Category,
    pub reason: &'static str,
    pub caution: bool,
}

const MARKERS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "pyproject.toml",
    "setup.py",
    "CMakeLists.txt",
    "go.mod",
    "Package.swift",
    "pubspec.yaml",
    "composer.json",
    "Makefile",
    "mix.exs",
    "Gemfile",
    "build.sbt",
];

pub fn classify_dir(dir: &Path) -> Option<Class> {
    let name = dir.file_name()?.to_str()?;
    match name {
        "node_modules" => Some(dep("Node modules. Reinstall with your package manager.")),
        ".venv" | "venv" => Some(dep("Python virtualenv. Recreate it from the project lockfile.")),
        ".next" => Some(build("Next.js build output.")),
        ".nuxt" => Some(build("Nuxt build output.")),
        ".output" => Some(build("Nitro or Nuxt output.")),
        ".turbo" => Some(build("Turborepo cache.")),
        ".parcel-cache" => Some(build("Parcel cache.")),
        ".vite" => Some(cache("Vite pre-bundle cache.")),
        "__pycache__" => Some(build("Python bytecode.")),
        ".pytest_cache" => Some(build("pytest cache.")),
        ".mypy_cache" => Some(build("mypy cache.")),
        ".ruff_cache" => Some(build("Ruff cache.")),
        ".tox" => Some(build("tox environments.")),
        ".dart_tool" => Some(build("Dart tool cache.")),
        "htmlcov" => Some(build("Coverage HTML report.")),
        "target" if marker_any(dir, &["Cargo.toml", "pom.xml"]) => {
            Some(build("Cargo or Maven build output."))
        }
        "build" | "dist" | "out" | "coverage" if near_project(dir) => {
            Some(build("Project build output."))
        }
        ".build" if marker_any(dir, &["Package.swift"]) => Some(build("Swift package build.")),
        ".gradle" if near_project(dir) => Some(cache("Project Gradle cache.")),
        ".cache" if near_project(dir) => Some(cache("Project tool cache.")),
        "Pods" if marker_any(dir, &["Podfile"]) => {
            Some(dep("CocoaPods dependencies. Reinstall with pod install."))
        }
        "vendor" if marker_any(dir, &["composer.json", "go.mod"]) => {
            Some(dep("Vendored dependencies. Reinstall from the lockfile."))
        }
        _ => None,
    }
}

fn build(reason: &'static str) -> Class {
    Class {
        category: Category::Build,
        reason,
        caution: false,
    }
}

fn cache(reason: &'static str) -> Class {
    Class {
        category: Category::Cache,
        reason,
        caution: false,
    }
}

fn dep(reason: &'static str) -> Class {
    Class {
        category: Category::Dependencies,
        reason,
        caution: true,
    }
}

fn near_project(dir: &Path) -> bool {
    dir.parent().is_some_and(has_project_marker)
        || dir
            .parent()
            .and_then(|parent| parent.parent())
            .is_some_and(has_project_marker)
}

fn marker_any(dir: &Path, names: &[&str]) -> bool {
    dir.parent()
        .is_some_and(|parent| names.iter().any(|name| parent.join(name).is_file()))
}

fn has_project_marker(dir: &Path) -> bool {
    let Ok(read) = fs::read_dir(dir) else {
        return false;
    };
    for entry in read.flatten() {
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if MARKERS.iter().any(|marker| text == *marker)
            || text.ends_with(".xcodeproj")
            || text.ends_with(".xcworkspace")
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn language_folders_match_the_project_that_owns_them() {
        assert!(classify_dir(Path::new("/Users/me/app/node_modules")).is_some());
        assert!(classify_dir(Path::new("/Users/me/app/.venv")).unwrap().caution);
        assert!(classify_dir(Path::new("/Users/me/app/venv")).unwrap().caution);
        assert!(classify_dir(Path::new("/Users/me/app/__pycache__")).is_some());
        assert!(classify_dir(Path::new("/Users/me/no-such-project/dist")).is_none());
        assert!(classify_dir(Path::new("/Users/me/no-such-project/build")).is_none());
        assert!(classify_dir(Path::new("/Users/me/no-such-project/bin")).is_none());

        let root = std::env::temp_dir().join(format!(
            "macspacefix-classify-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        ));
        fs::create_dir_all(root.join("web/dist")).unwrap();
        fs::write(root.join("web/package.json"), "{}").unwrap();
        fs::create_dir_all(root.join("java/target")).unwrap();
        fs::write(root.join("java/pom.xml"), "<project/>").unwrap();
        fs::create_dir_all(root.join("plain/dist")).unwrap();

        assert!(classify_dir(&root.join("web/dist")).is_some());
        assert!(classify_dir(&root.join("java/target")).is_some());
        assert!(classify_dir(&root.join("plain/dist")).is_none());
        let _ = fs::remove_dir_all(&root);
    }
}
