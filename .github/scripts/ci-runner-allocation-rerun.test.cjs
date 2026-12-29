"use strict";

const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const path = require("node:path");
const { describe, it } = require("node:test");
const {
	decideRerun,
	rerunFailedJobs,
} = require("./ci-runner-allocation-rerun.cjs");

const script = path.join(__dirname, "ci-runner-allocation-rerun.cjs");
const runnerFailure =
	"The job was not acquired by Runner of type hosted even after multiple attempts";
const capacityNotice =
	"Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times.";

function response(body, status = 200) {
	return { ok: status >= 200 && status < 300, status, json: async () => body };
}

function job(id, name, overrides = {}) {
	return {
		id,
		name,
		status: "completed",
		conclusion: "success",
		runner_id: 1000 + id,
		runner_name: `GitHub Actions ${id}`,
		...overrides,
	};
}

function abandoned(id, name) {
	return job(id, name, {
		conclusion: "cancelled",
		runner_id: 0,
		runner_name: "",
	});
}

function fixture({ jobs, annotations = {}, totalCount, runAttempt = "1" }) {
	const calls = [];
	const fetchImpl = async (url, options = {}) => {
		calls.push({ url, options });
		if (
			url.endsWith("/actions/runs/42/attempts/1/jobs?per_page=100") ||
			url.endsWith("/actions/runs/42/attempts/2/jobs?per_page=100")
		) {
			return response({ total_count: totalCount ?? jobs.length, jobs });
		}
		const annotationMatch = url.match(
			/\/check-runs\/(\d+)\/annotations\?per_page=100$/,
		);
		if (annotationMatch) {
			return response(annotations[annotationMatch[1]] ?? []);
		}
		throw new Error(`Unexpected request: ${url}`);
	};
	return {
		calls,
		decide: (overrides = {}) =>
			decideRerun({
				repository: "dallay/agentsync",
				runId: "42",
				runAttempt,
				maxAttempts: "3",
				aggregateJobs: [],
				token: "test-token",
				fetchImpl,
				...overrides,
			}),
	};
}

const exitCode = {
	annotation_level: "failure",
	message: "Process completed with exit code 1.",
};
const requiredAfterAbandonment = [
	exitCode,
	{
		annotation_level: "failure",
		message: "test-macos: expected success, got abandoned",
	},
];

const allocationFailure = [
	{ annotation_level: "failure", message: runnerFailure },
	{ annotation_level: "notice", message: capacityNotice },
];

describe("runner allocation re-run decision", () => {
	it("re-runs when the only failures are confirmed abandoned allocations", async () => {
		const test = fixture({
			jobs: [
				job(1, "Check"),
				abandoned(2, "Test (macos-latest)"),
				abandoned(3, "Build (macos-latest)"),
				job(4, "Test (ubuntu-latest)"),
			],
			annotations: { 2: allocationFailure, 3: allocationFailure },
		});
		assert.deepEqual(await test.decide(), {
			rerun: true,
			reason:
				"hosted runner allocation abandoned: Test (macos-latest), Build (macos-latest)",
		});
		assert.ok(
			test.calls.every(
				({ options }) => options.headers.authorization === "Bearer test-token",
			),
		);
	});

	it("re-runs when the only failures are an abandoned allocation and its aggregate", async () => {
		const test = fixture({
			jobs: [
				job(1, "Check"),
				abandoned(2, "Test (macos-latest)"),
				job(4, "CI / Required", { conclusion: "failure" }),
			],
			annotations: { 2: allocationFailure, 4: requiredAfterAbandonment },
		});
		assert.deepEqual(await test.decide({ aggregateJobs: ["CI / Required"] }), {
			rerun: true,
			reason: "hosted runner allocation abandoned: Test (macos-latest)",
		});
	});

	it("does not re-run a run that contains a real failure", async () => {
		const test = fixture({
			jobs: [
				abandoned(2, "Test (macos-latest)"),
				job(5, "Clippy", { conclusion: "failure" }),
			],
			annotations: { 2: allocationFailure },
		});
		assert.equal((await test.decide()).rerun, false);
	});

	it("does not re-run when the aggregate also failed for another reason", async () => {
		for (const extra of [
			"test-e2e: expected success or legitimate skipped, got failure",
			"build-targets: expected success, got skipped",
			"Unable to resolve action actions/checkout",
		]) {
			const test = fixture({
				jobs: [
					abandoned(2, "Test (macos-latest)"),
					job(4, "CI / Required", { conclusion: "failure" }),
				],
				annotations: {
					2: allocationFailure,
					4: [
						...requiredAfterAbandonment,
						{ annotation_level: "failure", message: extra },
					],
				},
			});
			assert.equal(
				(await test.decide({ aggregateJobs: ["CI / Required"] })).rerun,
				false,
				extra,
			);
		}
	});

	it("does not re-run an aggregate failure that reports no job", async () => {
		const test = fixture({
			jobs: [
				abandoned(2, "Test (macos-latest)"),
				job(4, "CI / Required", { conclusion: "failure" }),
			],
			annotations: { 2: allocationFailure, 4: [exitCode] },
		});
		assert.equal(
			(await test.decide({ aggregateJobs: ["CI / Required"] })).rerun,
			false,
		);
	});

	it("does not re-run when only the aggregate failed", async () => {
		const test = fixture({
			jobs: [
				job(1, "Check"),
				job(4, "CI / Required", { conclusion: "failure" }),
			],
		});
		assert.equal(
			(await test.decide({ aggregateJobs: ["CI / Required"] })).rerun,
			false,
		);
	});

	it("does not re-run a cancellation without the allocation annotation", async () => {
		const test = fixture({
			jobs: [abandoned(2, "Test (macos-latest)")],
			annotations: {
				2: [{ annotation_level: "notice", message: capacityNotice }],
			},
		});
		assert.equal((await test.decide()).rerun, false);
	});

	it("does not re-run a cancellation after a runner was assigned", async () => {
		const test = fixture({
			jobs: [job(2, "Test (macos-latest)", { conclusion: "cancelled" })],
			annotations: { 2: allocationFailure },
		});
		assert.equal((await test.decide()).rerun, false);
	});

	it("accepts a missing runner reported as null", async () => {
		const test = fixture({
			jobs: [
				job(2, "Build (macos-latest)", {
					conclusion: "cancelled",
					runner_id: null,
					runner_name: null,
				}),
			],
			annotations: { 2: allocationFailure },
		});
		assert.equal((await test.decide()).rerun, true);
	});

	it("stops after the configured number of attempts", async () => {
		const test = fixture({
			jobs: [abandoned(2, "Test (macos-latest)")],
			annotations: { 2: allocationFailure },
		});
		assert.equal((await test.decide({ runAttempt: "3" })).rerun, false);
		assert.equal(test.calls.length, 0);
	});

	it("fails closed when the job list is incomplete", async () => {
		const test = fixture({
			jobs: [abandoned(2, "Test (macos-latest)")],
			annotations: { 2: allocationFailure },
			totalCount: 150,
		});
		await assert.rejects(test.decide(), /incomplete/);
	});

	it("fails closed when the GitHub API request fails", async () => {
		await assert.rejects(
			decideRerun({
				repository: "dallay/agentsync",
				runId: "42",
				runAttempt: "1",
				maxAttempts: "3",
				aggregateJobs: [],
				token: "test-token",
				fetchImpl: async () => response({}, 403),
			}),
			/GitHub API request failed with status 403/,
		);
	});

	it("rejects malformed run coordinates", async () => {
		for (const overrides of [
			{ repository: "dallay/agentsync/../x" },
			{ runId: "42;rm" },
			{ runAttempt: "one" },
			{ maxAttempts: "0" },
		]) {
			await assert.rejects(
				fixture({ jobs: [] }).decide(overrides),
				/Invalid|Missing/,
				JSON.stringify(overrides),
			);
		}
	});
});

describe("runner allocation re-run request", () => {
	const currentRun = {
		id: 42,
		run_attempt: 1,
		status: "completed",
		workflow_id: 7,
		head_branch: "fix/branch name",
		event: "pull_request",
	};

	function rerunFixture(run, latestRunId = 42) {
		const calls = [];
		return {
			calls,
			rerun: () =>
				rerunFailedJobs({
					repository: "dallay/agentsync",
					runId: "42",
					runAttempt: "1",
					token: "test-token",
					fetchImpl: async (url, options) => {
						calls.push({ url, options });
						if (url.endsWith("/actions/runs/42")) {
							return response(run);
						}
						if (url.includes("/actions/workflows/7/runs?")) {
							return response({ workflow_runs: [{ id: latestRunId }] });
						}
						return { ok: true, status: 201, json: async () => ({}) };
					},
				}),
		};
	}

	it("re-runs only the failed jobs of the classified attempt", async () => {
		const test = rerunFixture(currentRun);
		assert.equal(await test.rerun(), true);
		assert.equal(test.calls.length, 3);
		assert.equal(
			test.calls[1].url,
			"https://api.github.com/repos/dallay/agentsync/actions/workflows/7/runs?branch=fix%2Fbranch%20name&event=pull_request&per_page=1",
		);
		assert.match(
			test.calls[2].url,
			/^https:\/\/api\.github\.com\/repos\/dallay\/agentsync\/actions\/runs\/42\/rerun-failed-jobs$/,
		);
		assert.equal(test.calls[2].options.method, "POST");
	});

	it("skips a stale decision when the run has moved on", async () => {
		for (const run of [
			{ ...currentRun, run_attempt: 2 },
			{ ...currentRun, run_attempt: 2, status: "in_progress" },
			{ ...currentRun, status: "queued" },
		]) {
			const test = rerunFixture(run);
			assert.equal(await test.rerun(), false, JSON.stringify(run));
			assert.equal(test.calls.length, 1);
		}
	});

	it("does not restart a run that a newer run of the branch replaced", async () => {
		// A re-run joins the pull request's concurrency group, which would cancel
		// the validation of a newer commit.
		const test = rerunFixture(currentRun, 43);
		assert.equal(await test.rerun(), false);
		assert.ok(test.calls.every(({ options }) => options.method !== "POST"));
	});
});

describe("runner allocation re-run command", () => {
	it("fails without a token instead of guessing", () => {
		const env = { ...process.env };
		delete env.GITHUB_TOKEN;
		const result = spawnSync(process.execPath, [script], {
			encoding: "utf8",
			env: {
				...env,
				GITHUB_REPOSITORY: "dallay/agentsync",
				RUN_ID: "42",
				RUN_ATTEMPT: "1",
				MAX_ATTEMPTS: "3",
			},
		});
		assert.equal(result.status, 1);
		assert.match(result.stderr, /Missing GitHub token/);
	});
});
