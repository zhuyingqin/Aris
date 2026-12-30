# Evidence Pre-check

The cheapest common integrity failure is hallucinated evidence: a claim cites a
number and a source file, and the file is missing or the number is not in it. That
needs no model call.

```
stage 1  evidence_check.py   deterministic, no model; catches HALLUCINATION (path missing, value absent)
stage 2  LlmReview           catches WRONG-BUT-REAL (the number exists but does not support the claim)
```

`verified` from stage 1 means only that the cited evidence exists, never that the
claim holds (`acceptance-gate.md`: the pre-check drives, the reviewer acquits). The
matcher fails closed: a pure number matches by numeric-token equality (`73.2`
matches `73.20`; `73` does not match `73.5`), anything inside a date, version,
fraction or other compound construct goes to the reviewer, and non-numeric values
match by normalized substring.

## Use

Resolve `evidence_check.py` per `integration-contract.md` §2 (Policy B: if
unresolved, warn and let the reviewer run anyway).

```bash
python3 "$EVIDENCE_CHECK" <root> --value 73.2 --source results/eval.json   # exit 0 if verified
python3 "$EVIDENCE_CHECK" <root> --batch claims.json                       # exit 1 if any claim's evidence is missing
```

`claims.json` is a list of `{"id", "value", "source"}` (source may be a glob
relative to root). Output per claim: `verified | path_missing | value_not_found`.

- `/result-to-claim`: before the reviewer call, mark claims with `path_missing` or
  `value_not_found` as **unsupported: evidence not found**, and pass each claim's
  pre-check status to the reviewer prompt.
- `/experiment-audit` (phantom results) and `/paper-claim-audit` (every number →
  its result file) can use the same batch check before their review.
