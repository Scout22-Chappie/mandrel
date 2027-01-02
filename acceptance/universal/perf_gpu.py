"""Sample Windows GPU Process Memory counters while a hardware MCP process runs."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import ctypes as c
import re
from threading import Event


class Item(c.Structure):
    # PDH_FMT_COUNTERVALUE_ITEM_W on x64, with PDH_FMT_LARGE (int64 union member).
    _fields_ = [('instance', c.c_wchar_p), ('status', c.c_uint32), ('value', c.c_int64)]


MORE_DATA = 0x800007D2
NO_DATA = 0x800007D5
NO_INSTANCE = 0x800007D1
LARGE = 0x400


def sample(pdh, counter, prefix, peaks):
    size, count = c.c_uint32(), c.c_uint32()
    args = (counter, LARGE, c.byref(size), c.byref(count))
    status = pdh.PdhGetFormattedCounterArrayW(*args, None) & 0xffffffff
    if status != MORE_DATA:
        return status
    buffer = c.create_string_buffer(size.value)
    status = pdh.PdhGetFormattedCounterArrayW(*args, buffer) & 0xffffffff
    if status:
        return status
    for item in (Item * count.value).from_buffer(buffer):
        if item.instance.startswith(prefix) and item.status in (0, 1):
            entry = peaks.setdefault(item.instance, dict(samples=0, peak_bytes=0))
            entry['samples'] += 1
            entry['peak_bytes'] = max(entry['peak_bytes'], item.value)
    return 0


def collect(pid, stop):
    result = dict(pid=pid, interval_ms=50, counters={}, errors=[])
    pdh = c.WinDLL('pdh')
    query = c.c_void_p()
    status = pdh.PdhOpenQueryW(None, 0, c.byref(query))
    if status:
        result['errors'].append(f'PdhOpenQueryW: 0x{status & 0xffffffff:08x}')
        return result
    try:
        counters = {}
        for name in ('Dedicated Usage', 'Shared Usage'):
            counter = c.c_void_p()
            path = rf'\GPU Process Memory(*)\{name}'
            status = pdh.PdhAddEnglishCounterW(query, path, 0, c.byref(counter))
            if status:
                result['errors'].append(f'{path}: 0x{status & 0xffffffff:08x}')
            else:
                counters[name] = counter
                result['counters'][name] = {}
        # Collect once more on shutdown before the MCP process exits.
        while counters:
            final = stop.is_set()
            status = pdh.PdhCollectQueryData(query) & 0xffffffff
            if status == 0:
                for name, counter in counters.items():
                    code = sample(pdh, counter, f'pid_{pid}_', result['counters'][name])
                    if code not in (0, NO_DATA, NO_INSTANCE, MORE_DATA):
                        result['errors'].append(f'{name}: 0x{code:08x}')
                        return result
            elif status != NO_DATA:
                result['errors'].append(f'PdhCollectQueryData: 0x{status:08x}')
                break
            if final:
                break
            c.windll.kernel32.Sleep(result['interval_ms'])
    finally:
        status = pdh.PdhCloseQuery(query)
        if status:
            result['errors'].append(f'PdhCloseQuery: 0x{status & 0xffffffff:08x}')
    return result


@contextmanager
def process_gpu_memory(pid, result):
    stop = Event()
    with ThreadPoolExecutor(max_workers=1) as executor:
        job = executor.submit(collect, pid, stop)
        try:
            yield
        finally:
            stop.set()
            data = job.result()
            data['status'] = 'sampled' if data['counters'].get('Dedicated Usage') else 'no dedicated samples'
            result['gpu_process_memory'] = data


# The full-size fixture has one texture and one tile per process. Historical
# executables can report the inclusive readback, but not its constituent spans.
TRANSFER = ('texture_read', 'texture_decode', 'texture_device', 'texture_allocate',
            'texture_pack', 'texture_upload', 'readback', 'texture_verify_unpack',
            'texture_encode', 'texture_write', 'texture_report', 'texture_release')
CONTROL = ('exchange_texture_input', 'exchange_texture_decode', 'exchange_texture_encode')
MEMORY = ('texture_luid', 'texture_local_usage_bytes', 'texture_local_budget_bytes')


def trace(path, stages, counters=()):
    wanted = {stage + '_ns' for stage in stages}.union(counters)
    events = {}
    for line in path.read_text(encoding='utf-8', errors='replace').splitlines():
        if not line.startswith('mandrel.perf '):
            continue
        _, label, value = line.split()
        if label in wanted:
            if label in events:
                raise ValueError(f'{path.name}: duplicate single-tile event {label}')
            events[label] = int(value)
    return events


def video_memory(result, gpu):
    # PID alone does not identify a particular adapter on a multi-GPU host.
    # Retain the raw PDH records, but don't attribute ambiguous peaks.
    instances = {}
    for counter, readings in result['gpu_process_memory']['counters'].items():
        for name, record in readings.items():
            match = re.search(r'_luid_0x([0-9a-f]+)_0x([0-9a-f]+)_phys_', name, re.I)
            if match:
                luid = int(match[1], 16) << 32 | int(match[2], 16)
                label = 'dedicated_peak' if counter == 'Dedicated Usage' else 'shared_peak'
                instances.setdefault(luid, {}).setdefault(label, []).append(record['peak_bytes'])
    luid = gpu.get('texture_luid')
    if luid is None and len(instances) == 1:
        luid = next(iter(instances))
    result['adapter_luid'] = None if luid is None else f'{luid:016x}'
    memory = result['video_memory_bytes'] = {}
    for key, values in instances.get(luid, {}).items():
        if len(values) == 1:
            memory[key] = values[0]
    if 'texture_local_usage_bytes' in gpu:
        memory['dxgi_local_usage'] = gpu['texture_local_usage_bytes']
        memory['dxgi_local_budget'] = gpu['texture_local_budget_bytes']
        memory['dxgi_local_headroom'] = memory['dxgi_local_budget'] - memory['dxgi_local_usage']


def texture_profile(root, result):
    gpu = trace(root / 'gpu.log', TRANSFER + ('readback_sync', 'readback_rows'), MEMORY)
    control = trace(root / 'control.log', CONTROL)
    ns = result['ns']
    for label, value in (gpu | control).items():
        if label.endswith('_ns'):
            ns[label[:-3]] = value
    if 'readback' in ns:
        ns['outside_readback'] = ns['gpu_transfer'] - ns['readback']
    if result['version'] == '0.7.1':
        required = set(TRANSFER + CONTROL + ('readback_sync', 'readback_rows'))
        missing = (required - ns.keys()) | (set(MEMORY) - gpu.keys())
        if missing:
            raise ValueError(f'incomplete texture trace: {sorted(missing)}')
        ns['texture_codec'] = ns['texture_decode'] + ns['texture_encode']
        ns['texture_disk'] = ns['texture_read'] + ns['texture_write']
        ns['texture_other'] = ns['gpu_transfer'] - sum(ns[key] for key in TRANSFER)
        if ns['texture_other'] < 0 or ns['readback_sync'] + ns['readback_rows'] > ns['readback']:
            raise ValueError('inconsistent texture timing intervals')
        result['trace'] = 'stages'
    else:
        result['trace'] = 'readback_only' if 'readback' in ns else 'not_verified'
    video_memory(result, gpu)
