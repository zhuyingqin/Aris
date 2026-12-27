// Python is a build-host tool only, not a runtime requirement.
const { spawnSync } = require('node:child_process');
const path = require('node:path');
const result = spawnSync(process.env.PYTHON || (process.platform === 'win32' ? 'python' : 'python3'),
  [path.join(__dirname, 'ocr', 'build.py')], { stdio: 'inherit' });
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
