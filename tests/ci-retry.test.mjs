// GitHub sometimes has no free macOS runner. The job then waits 15 minutes and is cancelled
// before a single step runs, and CI on main turns red although nothing is broken (run
// 51724519305, 2026-12-25). scripts/ci-retry.mjs decides when such a run is re-run.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { shouldRetry, MAX_ATTEMPTS } from '../scripts/ci-retry.mjs';

// Shaped like GET /repos/{owner}/{repo}/actions/runs/{id}/attempts/{n}/jobs, trimmed.
const passed = (name) => ({ name, conclusion: 'success', runner_name: 'GitHub Actions 1000001053', steps: Array(14).fill({}) });
// The macOS job from run 51724519305: never got a runner, ran no steps.
const neverStarted = { name: 'check (macos-latest)', conclusion: 'cancelled', runner_name: '', steps: [] };
const testsFailed = { name: 'check (ubuntu-24.04)', conclusion: 'failure', runner_name: 'GitHub Actions 1000001055', steps: Array(14).fill({}) };

test('re-runs a failed CI run whose macOS job never got a runner', () => {
  const jobs = [passed('check (windows-latest)'), passed('check (ubuntu-24.04)'), neverStarted];
  assert.equal(shouldRetry({ conclusion: 'failure', attempt: 1, jobs }), true);
});

test('does not re-run when a job really failed', () => {
  assert.equal(shouldRetry({ conclusion: 'failure', attempt: 1, jobs: [passed('check (windows-latest)'), testsFailed] }), false);
});

test('does not re-run when a real failure comes with a job that never started', () => {
  assert.equal(shouldRetry({ conclusion: 'failure', attempt: 1, jobs: [testsFailed, neverStarted] }), false);
});

test('does not re-run a run that someone cancelled by hand', () => {
  // A cancel from the Actions page gives the run the conclusion "cancelled", not "failure".
  assert.equal(shouldRetry({ conclusion: 'cancelled', attempt: 1, jobs: [neverStarted] }), false);
});

test('does not re-run a run that passed', () => {
  assert.equal(shouldRetry({ conclusion: 'success', attempt: 1, jobs: [passed('check (macos-latest)')] }), false);
});

test(`re-runs at most until attempt ${MAX_ATTEMPTS}`, () => {
  assert.equal(MAX_ATTEMPTS, 3);
  const jobs = [neverStarted];
  assert.equal(shouldRetry({ conclusion: 'failure', attempt: MAX_ATTEMPTS - 1, jobs }), true);
  assert.equal(shouldRetry({ conclusion: 'failure', attempt: MAX_ATTEMPTS, jobs }), false);
});

test('does not re-run when the job list is empty', () => {
  assert.equal(shouldRetry({ conclusion: 'failure', attempt: 1, jobs: [] }), false);
});
