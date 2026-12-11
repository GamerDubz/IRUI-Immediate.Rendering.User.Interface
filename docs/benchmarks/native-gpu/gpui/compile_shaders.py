import ctypes as c
from pathlib import Path
import sys

modules = ('quad', 'opaque_quad', 'shadow', 'path_tile', 'underline', 'monochrome_sprite',
           'subpixel_sprite', 'polychrome_sprite')
stages = (('vertex', 'vs'), ('fragment', 'ps'))
compiler = c.WinDLL('d3dcompiler_47.dll').D3DCompile
pointer = c.c_void_p
compiler.argtypes = [pointer, c.c_size_t, c.c_char_p, pointer, pointer, c.c_char_p, c.c_char_p,
                     c.c_uint, c.c_uint, c.POINTER(pointer), c.POINTER(pointer)]
compiler.restype = c.c_long


def read_blob(blob):
    if not blob:
        return b''
    methods = c.cast(blob, c.POINTER(c.POINTER(pointer))).contents
    start = c.WINFUNCTYPE(pointer, pointer)(methods[3])(blob)
    length = c.WINFUNCTYPE(c.c_size_t, pointer)(methods[4])(blob)
    result = c.string_at(start, length)
    c.WINFUNCTYPE(c.c_ulong, pointer)(methods[2])(blob)
    return result


source, output = map(Path, sys.argv[1:])
program = source.read_bytes()
output.mkdir(parents=True, exist_ok=True)
for module in modules:
    for stage, profile in stages:
        bytecode, errors = pointer(), pointer()
        result = compiler(program, len(program), source.name.encode(), None, None, f'{module}_{stage}'.encode(),
                          f'{profile}_4_1'.encode(), 1 << 15, 0, c.byref(bytecode), c.byref(errors))
        diagnostics, compiled = read_blob(errors), read_blob(bytecode)
        if result < 0 or not compiled.startswith(b'DXBC'):
            raise RuntimeError(f'{module}_{stage}: {diagnostics.decode(errors="replace")} ({result & 0xffffffff:#x})')
        (output / f'{module}_{profile}.cso').write_bytes(compiled)
print(f'Compiled {len(modules) * len(stages)} GPUI Direct3D shaders.')
