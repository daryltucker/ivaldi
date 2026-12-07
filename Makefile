# Professional Build Infrastructure
# Limit concurrency to nproc / 2 for stability
JOBS := $(shell echo $$(( $$(nproc) / 2 )))
CARGO = cargo --config 'build.jobs=$(JOBS)'
# Where cargo actually writes artifacts — .cargo/config.toml may relocate it off ./target
TARGET_DIR = $(shell cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')

# Colors for output
GREEN  := $(shell tput -Txterm setaf 2)
YELLOW := $(shell tput -Txterm setaf 3)
RESET  := $(shell tput -Txterm sgr0)

# Distro-rust machines (no rustup) have no llvm-tools-preview; point
# cargo-llvm-cov at the system LLVM, which matches rustc's LLVM there.
ifeq ($(shell command -v rustup),)
export LLVM_COV ?= $(shell command -v llvm-cov)
export LLVM_PROFDATA ?= $(shell command -v llvm-profdata)
endif

# Project metadata
PROJECT_NAME := ivaldi-mcp
IMAGE_NAME := daryltucker/ivaldi-mcp
TAG := latest

.PHONY: all build release install test test-coverage check lint clean dev-tools test-doc \
	vecdb-dev vecdb-verify vecdb-pin

# ---------------------------------------------------------------------------
# The vecdb handshake (planning/RELEASE.md §1b) — the only commands that ever
# touch the vecq/vecdb-common pin, Cargo.lock's vecdb entries, or the [patch]
# block in .cargo/config.toml. Nobody hand-edits those.
#   make vecdb-dev    VECDB=../vecdb-mcp  # working tree builds against the local checkout
#   make vecdb-verify VECDB=../vecdb-mcp  # scratch copy, full gate, prints `verified vecdb <sha>`
#   make vecdb-pin    TAG=v1.2.0          # vecdb tagged: pin it, drop the patch, gate
# ---------------------------------------------------------------------------
VECDB ?= ../vecdb-mcp

vecdb-dev:
	./scripts/vecdb_dev.sh $(VECDB)

vecdb-verify:
	./scripts/vecdb_verify.sh $(VECDB)

vecdb-pin:
	@test -n "$(TAG)" || { echo "usage: make vecdb-pin TAG=vX.Y.Z"; exit 1; }
	./scripts/vecdb_pin.sh $(TAG)

all: build

build:
	@echo "$(GREEN)Building $(PROJECT_NAME)...$(RESET)"
	$(CARGO) build --workspace

release:
	@echo "$(GREEN)Building release binaries...$(RESET)"
	$(CARGO) build --workspace --release
	# DISABLED: Auto-tagging removed because it fires on uncommitted local version bumps.
	# Tags are created manually by the maintainer. Preserved for history.
	#@VERSION=v$$(grep '^version' Cargo.toml | head -n 1 | awk -F'"' '{print $$2}'); \
	#if git status > /dev/null 2>&1; then \
	#	if git rev-parse $$VERSION >/dev/null 2>&1; then \
	#		echo "$(YELLOW)Tag $$VERSION already exists.$(RESET)"; \
	#	else \
	#		echo "$(GREEN)Creating git tag $$VERSION...$(RESET)"; \
	#		git tag -a $$VERSION -m "Release $$VERSION"; \
	#	fi \
	#fi

install: release
	@echo "$(GREEN)Installing to ~/.cargo/bin...$(RESET)"
	install -m 755 $(TARGET_DIR)/release/ivaldi ~/.cargo/bin/ivaldi
	install -m 755 $(TARGET_DIR)/release/ivaldi-server ~/.cargo/bin/ivaldi-server
	@echo "$(GREEN)Installed to ~/.cargo/bin$(RESET)"

# Dev-tool bootstrap: the gate must be runnable as written on a fresh machine.
dev-tools:
	@command -v cargo-nextest >/dev/null 2>&1 || { \
		echo "$(YELLOW)cargo-nextest not found; installing...$(RESET)"; \
		cargo install cargo-nextest --locked; \
	}
	@command -v cargo-llvm-cov >/dev/null 2>&1 || { \
		echo "$(YELLOW)cargo-llvm-cov not found; installing...$(RESET)"; \
		cargo install cargo-llvm-cov --locked; \
	}

# Lint is the suite's first step: seconds when cached, and a lint error must
# never surface only after the full run.
lint:
	@echo "$(GREEN)Running fmt + clippy...$(RESET)"
	$(CARGO) fmt --check
	# --all-targets is load-bearing: without it clippy skips #[cfg(test)] and
	# integration-test targets, which is exactly where lint rot hid before.
	$(CARGO) clippy --workspace --all-targets -- -D warnings

test-unit: dev-tools lint
	@echo "$(GREEN)Running unit/integration tests with nextest (jobs: $(JOBS))...$(RESET)"
	$(CARGO) nextest run --workspace

# nextest never runs doctests; without this step doc-fence rot hides: search.rs
# doctests were broken for months unnoticed.
test-doc:
	@echo "$(GREEN)Running doctests (cargo test --doc)...$(RESET)"
	$(CARGO) test --workspace --doc

test-coverage:
	@echo "$(GREEN)Generating coverage report...$(RESET)"
	$(CARGO) llvm-cov nextest --workspace --html

test-tier3: build
	@echo "$(GREEN)Running Tier 3: Real World Tests...$(RESET)"
	python3 tests/tier3_fresh_install.py

# The forensics-derived release gate: replays the recovered real-world
# failure classes (line-number trap batch, function update via query and
# anchor) and fails on any retry or duplication.
test-tier4-true: build
	@echo "$(GREEN)Running Tier 4: True Edit Session...$(RESET)"
	python3 tests/tier4_true_edit_session.py

# Every tier-4 script runs in `make test`: a gate that runs a subset is not a
# gate.
test-tier4-realistic: build
	@echo "$(GREEN)Running Tier 4: Realistic Edit...$(RESET)"
	python3 tests/tier4_realistic_edit.py

test-tier4-agent: build
	@echo "$(GREEN)Running Tier 4: Agent Session...$(RESET)"
	python3 tests/tier4_agent_session.py

# Live-call proofs over the wire: rename string safety, the
# append_to_section array form, real syslog timestamps.
test-tier4-live: build
	@echo "$(GREEN)Running Tier 4: rename_symbol / append_to_section / read_syslogs live calls...$(RESET)"
	python3 tests/tier4_rename_symbol.py
	python3 tests/tier4_append_to_section.py
	python3 tests/tier4_syslogs_timestamps.py

# Fault-injection proof of the Cedar load gate: a malformed .cedar
# file next to a valid deny set must refuse startup, never fall open to
# allow-all.
test-tier4-policy: build
	@echo "$(GREEN)Running Tier 4: policy fail-closed fault injection...$(RESET)"
	python3 tests/tier4_policy_failclosed.py

test: test-unit test-doc test-tier3 test-tier4-realistic test-tier4-agent test-tier4-true test-tier4-live test-tier4-policy

test-all: test

check: dev-tools lint
	@echo "$(GREEN)Running coverage enforcement...$(RESET)"
	./tests/scripts/enforce_coverage.py

# Docker targets
docker-build:
	@echo "$(GREEN)Building Docker image...$(RESET)"
	docker build -t $(IMAGE_NAME):$(TAG) .

docker-run:
	@echo "$(GREEN)Running in Docker...$(RESET)"
	docker run -it --rm $(IMAGE_NAME):$(TAG)

clean:
	@echo "$(YELLOW)Cleaning build artifacts...$(RESET)"
	$(CARGO) clean