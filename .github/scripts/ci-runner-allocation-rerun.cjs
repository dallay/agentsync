"use strict";

// Decides whether a completed workflow run failed only because GitHub could
// not allocate a hosted runner, and if so re-runs its failed jobs. A job
// cancelled for lack of a runner stays in the pull request rollup for the
// whole run attempt; only a new attempt supersedes it. Real failures are
// never re-run: any failed job that is not an abandoned allocation leaves the
// run as it is, and a declared aggregate job is accepted only when every error
// it reported is a job that was not acquired.

const RUNNER_ALLOCATION_ANNOTATION =
	"The job was not acquired by Runner of type hosted even after multiple attempts";
const API_BASE = "https://api.github.com";
const EXIT_CODE_ANNOTATION = /^Process completed with exit code \d+\.$/;
const ABANDONED_JOB_VERDICT =
	/^[\w-]+: expected success, got (?:abandoned|cancelled)$/;
const FAILED_CONCLUSIONS = new Set([
	"failure",
	"cancelled",
	"abandoned",
	"timed_out",
	"startup_failure",
	"action_required",
]);

function requireValue(value, label) {
	if (!value) {
		throw new Error(`Missing ${label}`);
	}
	return value;
}

function repositoryPath(repository) {
	if (
		!/^[\w.-]+\/[\w.-]+$/.test(requireValue(repository, "repository")) ||
		repository.split("/").some((part) => /^\.+$/.test(part))
	) {
		throw new Error("Invalid GitHub repository");
	}
	return repository.split("/").map(encodeURIComponent).join("/");
}

function positiveInteger(value, label) {
	if (!/^[1-9]\d*$/.test(requireValue(value, label))) {
		throw new Error(`Invalid ${label}`);
	}
	return Number(value);
}

async function request(url, token, fetchImpl, method = "GET") {
	const response = await fetchImpl(url, {
		method,
		headers: {
			accept: "application/vnd.github+json",
			authorization: `Bearer ${token}`,
			"x-github-api-version": "2022-11-28",
		},
	});
	if (!response.ok) {
		throw new Error(`GitHub API request failed with status ${response.status}`);
	}
	return response;
}

async function requestJson(url, token, fetchImpl) {
	return (await request(url, token, fetchImpl)).json();
}

async function failureMessages(job, repoPath, token, fetchImpl) {
	const annotations = await requestJson(
		`${API_BASE}/repos/${repoPath}/check-runs/${job.id}/annotations?per_page=100`,
		token,
		fetchImpl,
	);
	if (!Array.isArray(annotations)) {
		throw new Error("GitHub API response did not contain check annotations");
	}
	return annotations
		.filter((annotation) => annotation.annotation_level === "failure")
		.map((annotation) => annotation.message);
}

async function isAbandonedAllocation(job, repoPath, token, fetchImpl) {
	if (
		!["cancelled", "abandoned"].includes(job.conclusion) ||
		(job.runner_id !== 0 && job.runner_id !== null) ||
		job.runner_name
	) {
		return false;
	}
	return (await failureMessages(job, repoPath, token, fetchImpl)).includes(
		RUNNER_ALLOCATION_ANNOTATION,
	);
}

async function failedOnlyFromAbandonment(job, repoPath, token, fetchImpl) {
	const verdicts = (
		await failureMessages(job, repoPath, token, fetchImpl)
	).filter((message) => !EXIT_CODE_ANNOTATION.test(message));
	return (
		verdicts.length > 0 &&
		verdicts.every((message) => ABANDONED_JOB_VERDICT.test(message))
	);
}

async function decideRerun({
	repository,
	runId,
	runAttempt,
	maxAttempts,
	aggregateJobs = [],
	token,
	fetchImpl = fetch,
}) {
	const repoPath = repositoryPath(repository);
	const run = positiveInteger(runId, "workflow run ID");
	const attempt = positiveInteger(runAttempt, "workflow run attempt");
	const limit = positiveInteger(maxAttempts, "maximum attempts");
	requireValue(token, "GitHub token");
	if (attempt >= limit) {
		return {
			rerun: false,
			reason: `attempt ${attempt} reached the limit of ${limit}`,
		};
	}

	const jobsResponse = await requestJson(
		`${API_BASE}/repos/${repoPath}/actions/runs/${run}/attempts/${attempt}/jobs?per_page=100`,
		token,
		fetchImpl,
	);
	if (!Array.isArray(jobsResponse.jobs)) {
		throw new Error("GitHub API response did not contain workflow jobs");
	}
	if (jobsResponse.total_count !== jobsResponse.jobs.length) {
		throw new Error("GitHub API returned an incomplete job list");
	}

	const aggregates = new Set(aggregateJobs);
	const failed = jobsResponse.jobs.filter((job) =>
		FAILED_CONCLUSIONS.has(job.conclusion),
	);
	const abandoned = [];
	const failedAggregates = [];
	for (const job of failed) {
		if (await isAbandonedAllocation(job, repoPath, token, fetchImpl)) {
			abandoned.push(job.name);
		} else if (aggregates.has(job.name)) {
			failedAggregates.push(job);
		} else {
			return { rerun: false, reason: `${job.name} failed for another reason` };
		}
	}
	if (abandoned.length === 0) {
		return {
			rerun: false,
			reason: "no hosted runner allocation was abandoned",
		};
	}
	for (const job of failedAggregates) {
		if (!(await failedOnlyFromAbandonment(job, repoPath, token, fetchImpl))) {
			return { rerun: false, reason: `${job.name} failed for another reason` };
		}
	}
	return {
		rerun: true,
		reason: `hosted runner allocation abandoned: ${abandoned.join(", ")}`,
	};
}

// The re-run endpoint acts on the run's latest attempt, so a decision is
// applied only while that attempt is still the completed one it classified.
// A re-run also rejoins the run's concurrency group, where it would cancel
// the validation of a newer commit, so a run that a newer run of the same
// workflow, branch and event has replaced is left alone.
async function rerunFailedJobs({
	repository,
	runId,
	runAttempt,
	token,
	fetchImpl = fetch,
}) {
	const repoPath = repositoryPath(repository);
	const run = positiveInteger(runId, "workflow run ID");
	const attempt = positiveInteger(runAttempt, "workflow run attempt");
	requireValue(token, "GitHub token");
	const current = await requestJson(
		`${API_BASE}/repos/${repoPath}/actions/runs/${run}`,
		token,
		fetchImpl,
	);
	if (
		Number(current.run_attempt) !== attempt ||
		current.status !== "completed"
	) {
		return false;
	}
	const query = new URLSearchParams({
		branch: requireValue(current.head_branch, "run head branch"),
		event: requireValue(current.event, "run event"),
		per_page: "1",
	})
		.toString()
		.replaceAll("+", "%20");
	const latest = await requestJson(
		`${API_BASE}/repos/${repoPath}/actions/workflows/${positiveInteger(String(current.workflow_id), "workflow ID")}/runs?${query}`,
		token,
		fetchImpl,
	);
	if (
		!Array.isArray(latest.workflow_runs) ||
		Number(latest.workflow_runs[0]?.id) !== run
	) {
		return false;
	}
	await request(
		`${API_BASE}/repos/${repoPath}/actions/runs/${run}/rerun-failed-jobs`,
		token,
		fetchImpl,
		"POST",
	);
	return true;
}

async function main() {
	const options = {
		repository: process.env.GITHUB_REPOSITORY,
		runId: process.env.RUN_ID,
		runAttempt: process.env.RUN_ATTEMPT,
		token: process.env.GITHUB_TOKEN,
	};
	requireValue(options.token, "GitHub token");
	const decision = await decideRerun({
		...options,
		maxAttempts: process.env.MAX_ATTEMPTS,
		aggregateJobs: (process.env.AGGREGATE_JOBS || "")
			.split("\n")
			.map((name) => name.trim())
			.filter(Boolean),
	});
	if (!decision.rerun) {
		console.log(`Re-run skipped: ${decision.reason}.`);
	} else if (await rerunFailedJobs(options)) {
		console.log(`Re-run requested: ${decision.reason}.`);
	} else {
		console.log("Re-run skipped: the run has a newer or unfinished attempt.");
	}
}

if (require.main === module) {
	main().catch((error) => {
		console.error(error.message);
		process.exitCode = 1;
	});
}

module.exports = { decideRerun, rerunFailedJobs };
