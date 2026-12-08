class ToolFailure(Exception):
    def __init__(self, kind, message):
        super().__init__(message)
        self.kind = kind


def needs_action(message):
    return ToolFailure("needs_action", message)


def bad_input(message):
    return ToolFailure("bad_input", message)


def server_unavailable(message):
    return ToolFailure("server_unavailable", message)
