import asyncio
import ipaddress
import socket
import sys

LISTEN_HOST = sys.argv[1]
LISTEN_PORT = int(sys.argv[2])
ALLOWED = frozenset(host.lower() for host in sys.argv[3:])
HEADER_BYTES = 8192
HEADER_SECONDS = 10
CONNECT_SECONDS = 15
REFUSAL_SECONDS = 5
IDLE_SECONDS = 120
MOST_TUNNELS = 64
MOST_PER_COMMAND = 12
CHUNK = 65536

tunnels = 0
open_by_command = {}


def reply(status, reason):
    return ("HTTP/1.1 %d %s\r\nConnection: close\r\nContent-Length: 0\r\n\r\n" % (status, reason)).encode("ascii")


def target(line):
    parts = line.split()
    if len(parts) != 3 or parts[0] != "CONNECT" or not parts[2].startswith("HTTP/1."):
        return None
    host, separator, port = parts[1].rpartition(":")
    if not separator or port != "443" or host.lower() not in ALLOWED:
        return None
    return host.lower()


def public(address):
    parsed = ipaddress.ip_address(address.split("%")[0])
    if parsed.version == 6 and parsed.ipv4_mapped is not None:
        parsed = parsed.ipv4_mapped
    return parsed.is_global and not parsed.is_multicast


async def resolve(host):
    loop = asyncio.get_running_loop()
    found = await loop.getaddrinfo(host, 443, type=socket.SOCK_STREAM)
    return [item[4][0] for item in found if public(item[4][0])]


async def pipe(reader, writer):
    try:
        while True:
            data = await asyncio.wait_for(reader.read(CHUNK), IDLE_SECONDS)
            if not data:
                break
            writer.write(data)
            await writer.drain()
    except (asyncio.TimeoutError, OSError, ConnectionError):
        pass
    finally:
        try:
            writer.close()
        except OSError:
            pass


def source(writer):
    peer = writer.get_extra_info("peername")
    return peer[0] if peer else ""


async def read_request(reader):
    try:
        await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), REFUSAL_SECONDS)
    except (asyncio.IncompleteReadError, asyncio.LimitOverrunError, asyncio.TimeoutError):
        pass


async def handle(reader, writer):
    global tunnels
    command = source(writer)
    counted = False
    try:
        if open_by_command.get(command, 0) >= MOST_PER_COMMAND or tunnels >= MOST_TUNNELS:
            await read_request(reader)
            writer.write(reply(503, "Too Many Connections"))
            return
        open_by_command[command] = open_by_command.get(command, 0) + 1
        counted = True
        try:
            head = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), HEADER_SECONDS)
        except (asyncio.IncompleteReadError, asyncio.LimitOverrunError, asyncio.TimeoutError):
            writer.write(reply(400, "Bad Request"))
            return
        if len(head) > HEADER_BYTES:
            writer.write(reply(431, "Request Header Fields Too Large"))
            return
        host = target(head.split(b"\r\n", 1)[0].decode("latin-1"))
        if host is None:
            writer.write(reply(403, "Only HTTPS to package registries is allowed"))
            return
        try:
            addresses = await asyncio.wait_for(resolve(host), CONNECT_SECONDS)
        except (OSError, asyncio.TimeoutError):
            addresses = []
        if not addresses:
            writer.write(reply(403, "That registry did not resolve to a public address"))
            return
        try:
            upstream_reader, upstream_writer = await asyncio.wait_for(
                asyncio.open_connection(addresses[0], 443), CONNECT_SECONDS
            )
        except (OSError, asyncio.TimeoutError):
            writer.write(reply(502, "Bad Gateway"))
            return
        tunnels += 1
        try:
            writer.write(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            await writer.drain()
            await asyncio.gather(pipe(reader, upstream_writer), pipe(upstream_reader, writer))
        finally:
            tunnels -= 1
    except (OSError, ConnectionError):
        pass
    finally:
        if counted:
            open_by_command[command] -= 1
            if open_by_command[command] <= 0:
                del open_by_command[command]
        try:
            await writer.drain()
        except (OSError, ConnectionError):
            pass
        try:
            writer.close()
        except OSError:
            pass


async def main():
    server = await asyncio.start_server(handle, LISTEN_HOST, LISTEN_PORT, limit=HEADER_BYTES * 2)
    print("listening %d" % server.sockets[0].getsockname()[1], flush=True)
    async with server:
        await server.serve_forever()


asyncio.run(main())
