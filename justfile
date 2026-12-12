set shell := ["/bin/bash", "-c"]
set windows-shell := ["bash", "-c"]
set positional-arguments

# Show the available project commands.
help:
    @just --list --unsorted

# === Setup ===

# Install JavaScript dependencies and build the Rust CLI.
setup:
    pnpm install
    cargo build

# Clean generated build artifacts using the existing Make target.
clean:
    make clean

# === Rust ===

# Compile all Rust targets with all features enabled.
check:
    cargo check --all-targets --all-features

# Run Clippy across all Rust targets and fail on warnings.
clippy:
    cargo clippy --all-targets --all-features -- -D warnings

# Format Rust source files.
fmt:
    cargo fmt --all

# Check Rust formatting without changing files.
fmt-check:
    cargo fmt --all -- --check

# Run all Rust tests with all features enabled.
test:
    cargo test --all-features

# Run Rust library unit tests.
test-unit:
    cargo test --lib --all-features

# Run Rust integration test targets.
test-integration:
    cargo test --tests --all-features

# Run Rust documentation tests.
test-doc:
    cargo test --doc --all-features

# Build the Rust CLI.
build:
    cargo build

# Build the Rust CLI in release mode.
build-release:
    cargo build --release

# Generate Rust documentation without dependencies.
doc:
    cargo doc --no-deps --document-private-items

# Generate and open Rust documentation.
doc-open:
    cargo doc --no-deps --document-private-items --open

# Run the AgentSync CLI and pass through its arguments.
run *args:
    cargo run -- "$@"

# === JavaScript ===

# Run the npm wrapper's test script (TypeScript typecheck).
js-test:
    pnpm --filter @dallay/agentsync run test

# Run TypeScript typechecking for the npm wrapper.
js-typecheck:
    pnpm --filter @dallay/agentsync run typecheck

# Build the npm wrapper.
js-build:
    pnpm --filter @dallay/agentsync run build

# Check JavaScript, TypeScript, and JSON files with Biome.
biome-check:
    pnpm run biome:check

# Apply Biome's safe fixes and formatting.
biome-fix:
    pnpm run biome:fix

# === Documentation ===

# Start the documentation development server.
docs-dev:
    pnpm run docs:dev

# Build the documentation site.
docs-build:
    pnpm run docs:build

# Preview the built documentation site.
docs-preview:
    pnpm run docs:preview

# === Agent Configuration ===

# Apply the repository's AgentSync configuration.
agents-sync:
    pnpm run agents:sync

# Clean and re-apply the repository's AgentSync configuration.
agents-sync-clean:
    pnpm run agents:sync:clean

# === End-to-End Tests ===

# Run Docker-based end-to-end tests.
test-e2e:
    make e2e-test

# === Verification ===

# Run the existing full local verification pipeline without E2E by default.
ci:
    make verify-all

# Run the full local verification pipeline, including Docker-based E2E tests.
ci-e2e:
    RUN_E2E=1 make verify-all
