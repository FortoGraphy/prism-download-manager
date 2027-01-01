"""universal.py OUT FILE...: one Mach-O file for several processors (what Apple's lipo makes)."""
import struct
import sys

ALIGN = 14  # 16 KB, the page size of arm64


def main():
    out, *names = sys.argv[1:]
    parts = []
    for name in names:
        with open(name, 'rb') as f:
            parts.append(f.read())
    at = 8 + 20 * len(parts)
    header, body = struct.pack('>2I', 0xCAFEBABE, len(parts)), b''
    for data in parts:
        magic, processor, kind = struct.unpack_from('<3I', data)
        if magic != 0xFEEDFACF:
            sys.exit(f'{name} is no 64-bit Mach-O file')
        start = -(-(at + len(body)) >> ALIGN << ALIGN)
        body += b'\0' * (start - at - len(body)) + data
        header += struct.pack('>5I', processor, kind, start, len(data), ALIGN)
    with open(out, 'wb') as f:
        f.write(header + body)


main()
