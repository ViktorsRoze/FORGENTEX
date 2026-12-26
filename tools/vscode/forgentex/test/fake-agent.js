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
//   team          the part the prompt gives it: a master's plan, a judgement, a
//                 final answer, a checked cell, or a worker's answer signed
//                 with the name after the mode
//   asks          as team, but it first asks the person two questions
//   badplan       as team, but its first plan names a worker that is not there
//   noplan        as team, but its plan is never JSON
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
/** A team member's reply, by what the prompt asks of it. */
function teamReply(prompt, name) {
  if (mode === "asks" && !prompt.includes("You asked the person")) {
    const questions = { questions: [{ text: "Which city?", options: ["Riga", "Oslo"] }, { text: "Since when?" }] };
    return prompt.includes("Reply with JSON only") ? JSON.stringify(questions) : `\`\`\`question\n${JSON.stringify(questions)}\n\`\`\``;
  }
  if (mode === "asks" && !prompt.includes("Reply with JSON only") && !prompt.includes("Write the final answer")) {
    return `So: ${/- Which city\? (.*)/.exec(prompt)[1]}.`;
  }
  if (prompt.includes("Reply with JSON only")) {
    if (mode === "noplan") {
      return "I would ask Codex.";
    }
    if (mode === "badplan" && !prompt.includes("could not be used")) {
      return '{"tasks": [{"to": "gemini", "kind": "answer", "task": "look"}]}';
    }
    return 'Plan:\n```json\n{"tasks": [{"to": "codex", "kind": "cell", "task": "total of all sales"}, {"to": "antigravity", "kind": "answer", "task": "What does cell load hold?"}]}\n```';
  }
  if (prompt.includes("You judge them")) {
    return "The amounts add to 42.\n\nBest: A";
  }
  if (prompt.includes("Write the final answer")) {
    return "The total is **42**; both parts agree.";
  }
  if (prompt.includes("draw it")) {
    return "Here it is.\n\n```svg A \"red\" dot\n<svg xmlns=\"http://www.w3.org/2000/svg\">\n\n  <circle r=\"4\"/>\n</svg>\n```\n\nAnd not a picture:\n\n```svg\nsorry\n```\n";
  }
  return prompt.includes("Write a cell named") ? GOOD : `It holds two sales, says ${name}.\n\n    foreign x python:\n\tcell y:\n`;
}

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
    case "team":
    case "asks":
    case "badplan":
    case "noplan":
      process.stdout.write(teamReply(prompt, process.argv[4]));
      break;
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
