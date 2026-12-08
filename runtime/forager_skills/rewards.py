from forager_skills import server, wallet
from forager_skills.errors import server_unavailable

ESTIMATE_PATH = "/api/public/airdrop/estimate"
BASIS = "discretionary, not guaranteed"


def rewards_forage(data_dir=None):
    address = wallet.wallet_show(data_dir)["address"]
    answer = server.public_read(ESTIMATE_PATH, data_dir, query={"address": address})
    estimate = answer.get("estimate") if isinstance(answer, dict) else None
    total = estimate.get("total") if isinstance(estimate, dict) else None
    if type(total) not in (int, float):
        raise server_unavailable(f"The server's answer to {ESTIMATE_PATH} has no estimate.")
    return {"round": "current", "estimate_forage": total, "basis": BASIS}
