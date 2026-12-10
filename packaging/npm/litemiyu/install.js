'use strict';

// Runs after installation: replaces bin/litemiyu (a Node.js script) with a hard link to the program,
// so that the `litemiyu` command starts the program directly. Whatever goes wrong here, the script
// stays in place and still works, so this never fails the installation.

const fs = require('fs');
const path = require('path');
const { program } = require('./lib/platform.js');

try {
  const from = program();
  const to = path.join(__dirname, 'bin', 'litemiyu');
  const next = `${to}.new`;
  fs.rmSync(next, { force: true });
  try {
    fs.linkSync(from, next);
  } catch {
    fs.copyFileSync(from, next);
  }
  fs.chmodSync(next, 0o755);
  fs.renameSync(next, to);
  // The program now runs from bin/ here and finds the web search skill beside it, in
  // ../share/litemiyu/skills/web. Its SKILL.md names the scripts by the folder's real path.
  try {
    const skill = fs.realpathSync(path.join(__dirname, 'share', 'litemiyu', 'skills', 'web'));
    const file = path.join(skill, 'SKILL.md');
    const text = fs.readFileSync(file, 'utf8');
    if (text.includes('{dir}')) {
      fs.writeFileSync(file, text.split('{dir}').join(skill));
    }
  } catch {
    // Without the path the program leaves the skill out.
  }
} catch {
  // Keep the script.
}
