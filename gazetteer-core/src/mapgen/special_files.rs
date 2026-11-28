/// Well-known special filenames.
/// Entries containing `/` are matched as path suffixes (e.g. `.circleci/config.yml`).
static SPECIAL_FILENAMES: &[&str] = &[
    // Version control
    ".gitignore",
    ".gitattributes",
    ".gitkeep",
    // Documentation
    "README",
    "README.md",
    "README.txt",
    "README.rst",
    "CONTRIBUTING",
    "CONTRIBUTING.md",
    "CONTRIBUTING.txt",
    "CONTRIBUTING.rst",
    "LICENSE",
    "LICENSE.md",
    "LICENSE.txt",
    "CHANGELOG",
    "CHANGELOG.md",
    "CHANGELOG.txt",
    "CHANGELOG.rst",
    "SECURITY",
    "SECURITY.md",
    "SECURITY.txt",
    "CODEOWNERS",
    // Package management
    "requirements.txt",
    "Pipfile",
    "Pipfile.lock",
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "package.json",
    "package-lock.json",
    "yarn.lock",
    "npm-shrinkwrap.json",
    "Gemfile",
    "Gemfile.lock",
    "composer.json",
    "composer.lock",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "build.sbt",
    "go.mod",
    "go.sum",
    "Cargo.toml",
    "Cargo.lock",
    "mix.exs",
    "rebar.config",
    "project.clj",
    "Podfile",
    "Cartfile",
    "dub.json",
    "dub.sdl",
    // Config & linting
    ".env",
    ".env.example",
    ".editorconfig",
    "tsconfig.json",
    "jsconfig.json",
    ".babelrc",
    "babel.config.js",
    ".eslintrc",
    ".eslintignore",
    ".prettierrc",
    ".stylelintrc",
    "tslint.json",
    ".pylintrc",
    ".flake8",
    ".rubocop.yml",
    ".scalafmt.conf",
    ".isort.cfg",
    ".markdownlint.json",
    ".markdownlint.yaml",
    ".bandit",
    ".secrets.baseline",
    ".pypirc",
    "pyrightconfig.json",
    "mypy.ini",
    "tox.ini",
    ".yamllint",
    "sonar-project.properties",
    "renovate.json",
    "dependabot.yml",
    ".pre-commit-config.yaml",
    // Build tools
    "webpack.config.js",
    "rollup.config.js",
    "parcel.config.js",
    "gulpfile.js",
    "Gruntfile.js",
    "build.xml",
    "build.boot",
    "project.json",
    "build.cake",
    "MANIFEST.in",
    // Testing
    "pytest.ini",
    "phpunit.xml",
    "karma.conf.js",
    "jest.config.js",
    "cypress.json",
    ".nycrc",
    ".nycrc.json",
    ".coveragerc",
    // CI/CD
    ".travis.yml",
    ".gitlab-ci.yml",
    "Jenkinsfile",
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
    "appveyor.yml",
    "circle.yml",
    ".circleci/config.yml",
    ".github/dependabot.yml",
    "codecov.yml",
    // Docker
    ".dockerignore",
    "Dockerfile",
    "docker-compose.yml",
    "docker-compose.override.yml",
    // Cloud
    "serverless.yml",
    "firebase.json",
    "now.json",
    "netlify.toml",
    "vercel.json",
    "app.yaml",
    "terraform.tf",
    "main.tf",
    "cloudformation.yaml",
    "cloudformation.json",
    "ansible.cfg",
    "kubernetes.yaml",
    "k8s.yaml",
    // Database
    "schema.sql",
    "liquibase.properties",
    "flyway.conf",
    // Framework
    "next.config.js",
    "nuxt.config.js",
    "vue.config.js",
    "angular.json",
    "gatsby-config.js",
    "gridsome.config.js",
    // API
    "swagger.yaml",
    "swagger.json",
    "openapi.yaml",
    "openapi.json",
    // Runtime
    ".nvmrc",
    ".ruby-version",
    ".python-version",
    // Docs generators
    "mkdocs.yml",
    "_config.yml",
    "book.toml",
    "readthedocs.yml",
    ".readthedocs.yaml",
    // Package registry
    ".npmrc",
    ".yarnrc",
    ".npmignore",
    // Misc
    ".gitpod.yml",
    ".codeclimate.yml",
    "Vagrantfile",
];

/// Returns true if `path` matches the given special file pattern.
fn matches_special(path: &str, special: &str) -> bool {
    if special.contains('/') {
        path.ends_with(&format!("/{special}")) || path == special
    } else {
        let file_name = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path);
        file_name == special
    }
}

/// Check if a file path is a special file.
pub fn is_special_file(path: &str) -> bool {
    for &special in SPECIAL_FILENAMES {
        if matches_special(path, special) {
            return true;
        }
    }

    // Any .yml or .yaml file under .github/workflows/
    path.contains(".github/workflows/") && (path.ends_with(".yml") || path.ends_with(".yaml"))
}

/// Collect special files from the workspace file list, in the order they appear in SPECIAL_FILENAMES.
pub fn collect_special_files(workspace_files: &[String]) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();

    // First pass: files matching SPECIAL_FILENAMES order
    for &special in SPECIAL_FILENAMES {
        for f in workspace_files {
            if matches_special(f, special) && seen.insert(f.as_str()) {
                result.push(f.clone());
            }
        }
    }

    // Second pass: any remaining special files not matched by SPECIAL_FILENAMES
    for f in workspace_files {
        if is_special_file(f) && seen.insert(f.as_str()) {
            result.push(f.clone());
        }
    }

    result
}
