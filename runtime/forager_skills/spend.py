from forager_skills import budget_tools


def today(values):
    rows = budget_tools.entries()
    since = budget_tools.day_start_ms(values)
    spent = [row for row in rows if row.get("at_ms", 0) >= since]
    by_agent = {}
    tokens = {}
    for row in spent:
        agent = row.get("agent", "")
        by_agent[agent] = round(by_agent.get(agent, 0.0) + float(row.get("cost_usd", 0)), 4)
        tokens[agent] = tokens.get(agent, 0) + int(row.get("input_tokens", 0)) + int(row.get("output_tokens", 0))
    return {
        "spent_today_usd": round(sum(float(row.get("cost_usd", 0)) for row in spent), 4),
        "tokens_today": sum(int(row.get("input_tokens", 0)) + int(row.get("output_tokens", 0)) for row in spent),
        "by_agent": by_agent,
        "tokens_by_agent": tokens,
        "last_model": {row["agent"]: row["model"] for row in rows if row.get("agent") and row.get("model")},
    }
