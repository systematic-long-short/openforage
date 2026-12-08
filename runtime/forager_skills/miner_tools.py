from forager_skills import daemon, registry, set_up, settings


def miners_status(miners=None, data_dir=None):
    names = registry.asked(miners)
    states = registry.states(daemon.library_payload(data_dir), _chosen(), registry.stopped())
    return {"miners": {name: states[name] for name in names}}


def miners_start(miners=None, data_dir=None):
    names = registry.asked(miners)
    set_up.folder(data_dir)
    chosen = _chosen()
    searching = "signals" in names and "signals" in chosen
    payload = daemon.start_search(data_dir) if searching else daemon.library_payload(data_dir)
    states = registry.states(payload, chosen, registry.mark(names, False))
    return {"miners": {name: states[name] for name in names}}


def miners_stop(miners=None, data_dir=None):
    names = registry.asked(miners)
    registry.mark(names, True)
    if "signals" in names:
        daemon.stop_library(data_dir)
    return {"miners": {name: dict(registry.STOPPED) for name in names}}


def forager_stop(miners=None, data_dir=None):
    return {"status": "stopped", **miners_stop(miners, data_dir)}


def _chosen():
    return tuple(settings.read().get("miners", ["signals"]))
