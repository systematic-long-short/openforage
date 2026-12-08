import asyncio
import threading

START_WAIT_SECONDS = 10


async def _pipe(reader, writer):
    try:
        while data := await reader.read(65536):
            writer.write(data)
            await writer.drain()
    except (ConnectionError, OSError):
        pass
    finally:
        writer.close()


async def _connect(local_reader, local_writer, path):
    try:
        remote_reader, remote_writer = await asyncio.open_unix_connection(path)
    except OSError:
        local_writer.close()
        return
    await asyncio.gather(_pipe(local_reader, remote_writer), _pipe(remote_reader, local_writer))


def _handler(path):
    return lambda reader, writer: _connect(reader, writer, path)


async def _serve(bridges, ready):
    servers = [await asyncio.start_server(_handler(path), "127.0.0.1", port) for port, path in bridges]
    ready.set()
    await asyncio.gather(*(server.serve_forever() for server in servers))


def parse(text):
    bridges = []
    for item in filter(None, text.split(";")):
        port, _, path = item.partition("=")
        bridges.append((int(port), path))
    return bridges


def start(bridges):
    ready = threading.Event()
    threading.Thread(target=lambda: asyncio.run(_serve(bridges, ready)), daemon=True).start()
    if not ready.wait(START_WAIT_SECONDS):
        raise RuntimeError("the gate's loopback bridge did not start inside the sandbox")
