#!/usr/bin/env node
// A stand-in for an agent's command-line program, for test/agents-check.js.
// It reads the prompt from standard input, as Claude Code and Codex do, and
// answers by the mode it is given:
//
//   good          a correct cell, wrapped in prose and a code fence
//   repair        a cell that does not check; asked again with the
//                 checker's diagnostics, a correct one
//   never         a cell that does not check, every time
//   prose         no cell at all
//   fail          an error on standard error, and a failing exit
//   slow          nothing for a minute, so the run can be stopped
//   lastmessage   the cell written to the file named after the mode, as
//                 `codex exec -o <file>` does, with chatter on stdout
//
// With FAKE_AGENT_LOG set, each prompt is appended to that file.

const fs = require("fs");

const mode = process.argv[2];
const out = process.argv[3];

const GOOD = [
  "cell total_sales effects [alloc]:",
  "    let total: i64 = 0",
  "    for sale in sales:",
  "        total += sale.amount",
  "    show(total)"
].join("\n");
const BAD = GOOD.replace("let total: i64 = 0", "let total: str = 0");

let prompt = "";
process.stdin.on("data", (chunk) => {
  prompt += chunk;
});
process.stdin.on("end", () => {
  if (process.env.FAKE_AGENT_LOG) {
    fs.appendFileSync(process.env.FAKE_AGENT_LOG, `${prompt}\n=====\n`);
  }
  const repairing = prompt.includes("does not check");
  switch (mode) {
    case "good":
      process.stdout.write(`Here is the cell:\n\n\`\`\`fgx\n${GOOD}\n\`\`\`\n\nIt adds the amounts.\n`);
      break;
    case "repair":
      process.stdout.write(repairing ? `${GOOD}\n` : `${BAD}\n`);
      break;
    case "never":
      process.stdout.write(`${BAD}\n`);
      break;
    case "prose":
      process.stdout.write("I would add the amounts up.\n");
      break;
    case "fail":
      process.stderr.write("Not signed in. Run the sign-in command first.\n");
      process.exit(3);
      break;
    case "slow":
      setTimeout(() => process.stdout.write(`${GOOD}\n`), 60000);
      break;
    case "lastmessage":
      process.stdout.write("thinking…\nreading the notebook…\n");
      fs.writeFileSync(out, `${GOOD}\n`);
      break;
    default:
      process.stderr.write(`unknown mode ${mode}\n`);
      process.exit(2);
  }
});
