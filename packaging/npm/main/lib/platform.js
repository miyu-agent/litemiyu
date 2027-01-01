'use strict';

// Which package holds the programs for this machine, and where it is.

const path = require('path');

// Each command and the program behind it. litemiyu is the former name of mi.
const COMMANDS = { mi: 'mi', 'mi-config': 'mi-config', 'mi-mcp': 'mi-mcp', litemiyu: 'mi' };
const PACKAGES = {
  'linux x64': '@miyu-agent/mi-agent-linux-x64',
  'linux arm64': '@miyu-agent/mi-agent-linux-arm64',
  'darwin arm64': '@miyu-agent/mi-agent-darwin-arm64',
};

function root() {
  const name = PACKAGES[`${process.platform} ${process.arch}`];
  if (!name) {
    throw new Error(
      `there is no prebuilt program for ${process.platform} ${process.arch}. ` +
        'Supported: Linux x64, Linux arm64, macOS arm64.'
    );
  }
  try {
    return path.dirname(require.resolve(`${name}/package.json`));
  } catch {
    throw new Error(
      `the package ${name} is not installed. It is an optional dependency of mi-agent: ` +
        'install again without --omit=optional (or --no-optional).'
    );
  }
}

module.exports = { COMMANDS, root };
