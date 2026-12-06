# Writing Principles

Reference for `paper-plan` (shaping the story) and `paper-write` (drafting and
revision). Read before locking the framing, before drafting the Abstract and
Introduction, and whenever Related Work reads like a list or the prose feels
generic or AI-shaped.

## Narrative

A paper is a **short, rigorous, evidence-backed technical story** (Neel Nanda),
organized around **one thing** that was previously absent or non-obvious
(Karpathy). By the end of the Introduction the reader knows the **What** (1-3
specific claims), the **Why** (the evidence) and the **So What** (why the community
should care). Every section serves that story; experiments, related work and
discussion support the main claim rather than running as mini-papers.

**One-sentence test.** "We prove X converges under Y." / "Method A improves B by
15% on C." / "We identify failure mode D and propose E that removes it." If you
cannot write one, the contribution is vague, the evidence is not tied to the
claims, or the story is not settled.

## Launch mindset

Lead with the strongest genuine contribution and its decisive evidence. Put
claim-defining assumptions and scope where the claim is made; consolidate broader
limitations in one place. Keep unfavorable results in the tables and explain the
concrete tradeoff when the evidence supports one, otherwise state it neutrally.
Keep prompts, revision history and defensive disclaimers out of the manuscript.
Avoid speculative edge-case machinery and mechanical rubrics. In surveys, tell the
story through connections among works instead of one long lecture per paper.

## Where effort goes

Spend roughly equal time on the Abstract, the Introduction, the figures, and
everything else combined. Reviewers read title → abstract → introduction →
Figure 1 → the rest and often judge before the method section, so make the value
legible in the first two pages and never bury the contribution after Section 3.

## Abstract (Farquhar's five sentences)

What you achieved; why the problem matters and is hard; how you approached it;
what evidence supports it; the number, result or guarantee to remember. State the
specific contribution in the first one or two sentences, include at least one
quantitative result, make it readable without the paper, avoid undefined acronyms
and citation-dependent explanations. Delete any opening that fits every ML paper
("Large language models have achieved remarkable success...").

## Introduction

About 1-1.5 pages in two-column format; the method appears by page 2-3. Structure:
hook (the problem and why now) → challenge (why it is hard, why prior work falls
short) → approach and key insight → 2-4 contribution bullets → results preview →
optional roadmap.

Bullets must be specific and falsifiable, 1-2 lines each: ✅ "We prove X converges
in O(n log n) under Y", "Architecture Z reduces memory by 40%"; ❌ "We study problem
X", "We perform extensive experiments". A reviewer should be able to agree or
disagree with each.

## Sentences and paragraphs (Gopen & Swan)

- Keep subject and verb close; move the main verb early.
- Context at the start, the important information at the end ("When using
  attention, accuracy improves by 15%"); old information before new.
- One paragraph, one job: point first, support in the middle, reinforcement or
  transition last.
- Put actions in verbs ("we analyzed", not "we performed an analysis of").
- Before an equation, theorem or result, say why it matters.
- Replace ambiguous `this`/`it`/`these` with a noun ("These ablation results show
  the method is robust to label noise").
- Cut fillers: actually, very, really, quite, basically, essentially, Importantly,
  Notably, "It is worth noting that".

## Word choice

- Hedge (may, might, potentially) only where uncertainty is real.
- Specific over vague: accuracy/F1/latency instead of "performance", "+X%" instead
  of "improves", "1B parameters" instead of "large", "3x faster" instead of "fast".
- One term per concept throughout (not model/network/architecture interchangeably).
- "Combine/modify/extend" makes work sound incremental; "develop/propose/
  introduce/characterize" where it is accurate.

## Mathematics

State assumptions formally before the theorem, pair derivations with intuition
(keep some in the main text), define every symbol at first use, never reuse a
symbol with a different meaning. Notation: scalars $x$, vectors $\mathbf{x}$,
matrices $\mathbf{W}$, sets $\mathcal{X}$, named functions $\mathrm{softmax}$.

## Figures

Figure 1 explains the core idea, shows the comparison that justifies the paper, or
summarizes the main claim. Captions are self-contained (what is compared, what to
notice); no title inside the figure; vector output (PDF/EPS); colorblind-safe
palettes without red-green pairs, readable in grayscale, with line styles and
markers as well as color.

## Related work and citations

Organize by method family or research question, not paper by paper. Expand the
search for missing key references; verify every citation (`citation-discipline.md`);
normalize keys and style.

## Pre-submission checklist

- [ ] Contribution stated in one sentence; What / Why / So What clear by the end of the Introduction
- [ ] Every major experiment supports a stated claim
- [ ] Five-part abstract; Introduction ≤ ~1.5 pages; method by page 2-3; 2-4 concrete bullets
- [ ] Limitations stated; terminology consistent; no generic openings; hedging only where real
- [ ] Self-contained captions; vector, colorblind-safe figures
- [ ] Citations verified; error bars and statistics clear; compute and code/data availability stated
