// Under a rule in "Why am I seeing this?" (ADR-0040): how that rule did where it was tested,
// in plain words, with a link to the measurement on the Accuracy page. Nothing for a rule
// that was not measured: the box already says what the rule does not establish.

import { itemsForRule } from "../lib/accuracy";
import type { Rule } from "../lib/rules";
import { href } from "../lib/route";

export function Tested({ rule }: { rule: Rule }) {
  const items = itemsForRule(rule.id);
  if (items.length === 0) return null;
  return (
    <div className="acc-tested">
      <p className="why-label">How this rule did where it was tested</p>
      <ul className="evidence">
        {items.map((x) => (
          <li key={x.row.id}>
            {x.plain.cases} {x.outcome}{" "}
            <a href={href({ page: "accuracy", row: x.row.id })}>About this test</a>
          </li>
        ))}
      </ul>
      <p className="small muted">A test on other wallets, not the chance that this lead is right.</p>
    </div>
  );
}
