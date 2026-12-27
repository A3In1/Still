// Re-runs a CI run that failed only because GitHub never gave a job a runner.
//
// GitHub's macOS runners are sometimes all busy. The job then waits about 15 minutes and is
// cancelled before any step runs, and CI turns red although no test ran (run 51724519305).
// .github/workflows/ci-retry.yml calls this script after every failed CI run. It re-runs the
// failed jobs only when every job that did not pass never started, so a real test failure is
// never re-run and still shows red.
//
// Usage (in Actions): GH_TOKEN=… REPO=owner/name RUN_ID=… ATTEMPT=… node scripts/ci-retry.mjs
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

/** The run is re-run while its attempt number is below this, so at most two extra tries. */
export const MAX_ATTEMPTS = 3;

/** True when GitHub never gave the job a runner: no runner name and no steps. */
const neverStarted = (job) => !job.runner_name && (job.steps ?? []).length === 0;

/**
 * Decides whether a finished CI run attempt should be re-run.
 * @param {{ conclusion: string, attempt: number, jobs: Array<{ conclusion: string, runner_name?: string, steps?: unknown[] }> }} run
 */
export function shouldRetry({ conclusion, attempt, jobs }) {
  // A run cancelled by hand has the conclusion "cancelled"; only "failure" is retried.
  if (conclusion !== 'failure' || attempt >= MAX_ATTEMPTS) return false;
  const notPassed = jobs.filter((job) => !['success', 'skipped'].includes(job.conclusion));
  return notPassed.length > 0 && notPassed.every(neverStarted);
}

function main() {
  const { REPO, RUN_ID, ATTEMPT } = process.env;
  const gh = (...args) => execFileSync('gh', args, { encoding: 'utf8' });
  const run = JSON.parse(gh('api', `repos/${REPO}/actions/runs/${RUN_ID}/attempts/${ATTEMPT}`));
  const { jobs } = JSON.parse(gh('api', `repos/${REPO}/actions/runs/${RUN_ID}/attempts/${ATTEMPT}/jobs?per_page=100`));
  if (!shouldRetry({ conclusion: run.conclusion, attempt: Number(ATTEMPT), jobs })) {
    console.log(`Run ${RUN_ID} attempt ${ATTEMPT}: not re-run (a job really failed, or no tries left).`);
    return;
  }
  const stuck = jobs.filter(neverStarted).map((job) => job.name).join(', ');
  console.log(`Run ${RUN_ID} attempt ${ATTEMPT}: ${stuck} never got a runner. Re-running the failed jobs.`);
  gh('run', 'rerun', RUN_ID, '--failed', '--repo', REPO);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
