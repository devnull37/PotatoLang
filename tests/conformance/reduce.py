#!/usr/bin/env python3
"""Bounded ddmin over statements/whole blocks, then constants (predicate checks validity)."""
import re


def units(lines):
    """Balanced blocks and individual statements can be removed without dangling end."""
    stack, spans = [], []
    for i, line in enumerate(lines):
        text = line.strip()
        if re.match(r"(?:fn|if|for|while|test)\b", text):
            stack.append(i)
        elif text == "end":
            if stack:
                spans.append((stack.pop(), i + 1))
        elif not re.match(r"(?:else|elif)\b", text) and text:
            spans.append((i, i + 1))
    return sorted(spans, key=lambda x: x[1] - x[0], reverse=True)


def shrink(source, predicate, budget=120):
    """Locally minimal under deletion/constant simplification, bounded by engine runs."""
    remaining = budget

    def accept(candidate):
        nonlocal remaining
        if remaining <= 0 or not candidate.strip() or candidate == source:
            return False
        remaining -= 1
        return predicate(candidate)

    changed = True
    while changed and remaining > 0:
        changed = False
        lines = source.splitlines(keepends=True)
        spans = units(lines)
        # ddmin chunks of removable statements first; then single statements/blocks.
        singles = [i for i, j in spans if j == i + 1]
        width = max(1, len(singles) // 2)
        while width > 1 and remaining > 0:
            for start in range(0, len(singles), width):
                remove = set(singles[start:start + width])
                candidate = "".join(x for i, x in enumerate(lines) if i not in remove)
                if accept(candidate):
                    source, changed = candidate, True
                    break
            if changed:
                break
            width //= 2
        if changed:
            continue
        for lo, hi in spans:
            candidate = "".join(lines[:lo] + lines[hi:])
            if accept(candidate):
                source, changed = candidate, True
                break
    # Only replace number tokens outside quotes/comments; never rename conf_123.
    tokens = re.compile(r'''"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\#.*|(?<![\w.])(?:\d+\.\d+(?:e[+-]?\d+)?|\d+)(?![\w.])''', re.I)
    for m in reversed(list(tokens.finditer(source))):
        if not m.group()[0].isdigit():
            continue
        for value in ("0", "1", "2", "-1"):
            candidate = source[:m.start()] + value + source[m.end():]
            if accept(candidate):
                source = candidate
                break
    return source


def structural_key(source):
    # Group the same reduced operation despite generated function/record IDs and salts.
    source = re.sub(r"\b(?:conf|rec|Point|coerce|mutate)_\d+\b", "generated", source)
    return re.sub(r"(?<![\w.])\d+(?![\w.])", "N", source)
