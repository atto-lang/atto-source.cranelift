// Trusted in-process receipt comparison; NOT authentication or execution.
const fields = ['backend','source','compiler','profile'];
const sha = v => typeof v === 'string' && /^[0-9a-f]{64}$/.test(v) && v !== '0'.repeat(64);
const backend = v => typeof v === 'string' && /^[a-z][a-z0-9.-]{0,63}$/.test(v);
function validScope(s) {
  return s !== null && typeof s === 'object' && backend(s.backend) &&
    fields.slice(1).every(k => sha(s[k]));
}
function validReceipt(r, stage) {
  return validScope(r) && r.stage === stage && r.scope === 'actual' &&
    r.status === 'pass' && sha(r.artifact);
}
// The caller MUST independently authenticate both issuers and establish
// actual execution. No untrusted JSON boolean can substitute for that gate.
export function compose(expected, build, run, trustBuild, trustRun) {
  if (!validScope(expected) || !validReceipt(build,'compile') ||
      !validReceipt(run,'execute') || trustBuild !== true || trustRun !== true)
    return false;
  return fields.every(k => expected[k] === build[k] && expected[k] === run[k]) &&
    build.artifact === run.artifact;
}
