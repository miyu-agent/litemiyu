'use strict';

// Runs after installation: puts hard links to the programs in bin/, over the Node.js scripts there, so that
// the commands start the programs directly. The programs look for each other in their own directory and for
// the web tool in ../share/mi-agent/tools, so that is linked too, first. Whatever goes wrong, the scripts
// that are still in place work, so this never fails the installation.

const fs = require('fs');
const path = require('path');
const { COMMANDS, root } = require('./lib/platform.js');

function link(from, to) {
  const next = `${to}.new`;
  fs.mkdirSync(path.dirname(to), { recursive: true });
  fs.rmSync(next, { force: true });
  try {
    fs.linkSync(from, next);
  } catch {
    fs.copyFileSync(from, next);
  }
  fs.chmodSync(next, 0o755);
  fs.renameSync(next, to);
}

try {
  const from = root();
  // The main program comes last: once it is here, everything it looks for is here.
  const web = 'share/mi-agent/tools/web';
  link(path.join(from, web), path.join(__dirname, web));
  for (const [command, program] of Object.entries(COMMANDS).reverse()) {
    link(path.join(from, 'bin', program), path.join(__dirname, 'bin', command));
  }
} catch {
  // Keep the scripts.
}
