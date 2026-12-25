import logging
import os
import tempfile
import threading
import urllib.request
import re
import datetime
import time
from pathlib import Path
from typing import Optional

from mitdx import __version__

logger = logging.getLogger(__name__)

# Safety cap for the holiday HTML response (normally a few tens of KiB).
_MAX_HOLIDAY_RESPONSE_BYTES = 2 * 1024 * 1024  # 2 MiB

# Provide a simple local cache function
CACHE_DIR = Path.home() / '.mitdx'
CACHE_FILE = CACHE_DIR / 'holiday.csv'

def _fetch_holiday_data():
    req = urllib.request.Request(
        'https://www.tdx.com.cn/url/holiday/',
        headers={'User-Agent': f'Mozilla/5.0 mitdx/{__version__}'},
    )
    with urllib.request.urlopen(req, timeout=5) as response:
        raw = response.read(_MAX_HOLIDAY_RESPONSE_BYTES + 1)
        if len(raw) > _MAX_HOLIDAY_RESPONSE_BYTES:
            raise ValueError(
                f"Holiday response exceeded {_MAX_HOLIDAY_RESPONSE_BYTES} bytes"
            )
        text = raw.decode('gbk', errors='replace')
        ret = re.findall(r'<textarea id="data" style="display:none;">([\s\S]+?)</textarea>', text, re.M)
        if ret:
            return ret[0].strip()
        return ""

def _get_holidays_from_cache():
    try:
        if not CACHE_DIR.exists():
            CACHE_DIR.mkdir(parents=True, exist_ok=True)
    except OSError:
        pass  # Handle read-only file systems gracefully

    # Refresh cache if older than 7 days or not exists
    try:
        if CACHE_FILE.exists():
            mtime = CACHE_FILE.stat().st_mtime
            if (datetime.datetime.now().timestamp() - mtime) < 7 * 24 * 3600:
                return CACHE_FILE.read_text(encoding='utf-8')
    except OSError:
        pass

    # Fetch new
    try:
        data = _fetch_holiday_data()
    except Exception as e:
        logger.warning("Failed to fetch holiday data from TDX server: %s", e)
        data = ""

    if data:
        tmp_path = None
        replaced = False
        try:
            with tempfile.NamedTemporaryFile(
                dir=CACHE_DIR, delete=False, mode='w', encoding='utf-8'
            ) as tmp:
                tmp_path = tmp.name
                tmp.write(data)
            os.replace(tmp_path, CACHE_FILE)
            replaced = True
        except OSError:
            pass
        finally:
            if not replaced and tmp_path is not None:
                try:
                    os.unlink(tmp_path)
                except OSError:
                    pass
    else:
        try:
            if CACHE_FILE.exists():
                # Fallback to old cache if network failed
                data = CACHE_FILE.read_text(encoding='utf-8')
        except OSError:
            pass

    return data

# Module level cached set of Chinese holiday date strings "YYYY-MM-DD"
_CN_HOLIDAYS = None
_HOLIDAY_LOCK = threading.Lock()

# Cooldown between fetch retries while holiday data is unavailable, so a
# batch of is_holiday() calls does not hammer the network (5s timeout each).
FETCH_RETRY_COOLDOWN_SECONDS = 60
_last_failed_fetch = None  # monotonic timestamp of the last failed/empty load

def _load_holidays():
    global _CN_HOLIDAYS, _last_failed_fetch
    if _CN_HOLIDAYS is not None:
        return _CN_HOLIDAYS

    with _HOLIDAY_LOCK:
        if _CN_HOLIDAYS is not None:
            return _CN_HOLIDAYS

        if (
            _last_failed_fetch is not None
            and time.monotonic() - _last_failed_fetch < FETCH_RETRY_COOLDOWN_SECONDS
        ):
            # Recent failure: degrade to weekend-only without refetching.
            # Nothing is cached permanently; retry once the cooldown elapses.
            return set()

        holidays = set()
        csv_data = _get_holidays_from_cache()
        if csv_data:
            for line in csv_data.split('\n'):
                parts = line.strip().split('|')
                if len(parts) >= 3:
                    date_str = parts[0] # YYYYMMDD
                    country = parts[2]
                    if country == '中国' and len(date_str) == 8:
                        formatted = f"{date_str[:4]}-{date_str[4:6]}-{date_str[6:8]}"
                        holidays.add(formatted)

        if not holidays:
            # Do NOT cache an empty/missing dataset: leave _CN_HOLIDAYS as None
            # so a later call retries the fetch. Caching an empty set here would
            # silently report statutory holidays as trading days for the whole
            # process lifetime. The cooldown throttles the retries.
            _last_failed_fetch = time.monotonic()
            logger.warning(
                "Holiday data unavailable; falling back to weekend-only detection "
                "(statutory holidays may be reported as trading days). "
                "Will retry after a %ds cooldown.",
                FETCH_RETRY_COOLDOWN_SECONDS,
            )
            return holidays

        _CN_HOLIDAYS = holidays
        _last_failed_fetch = None
        return _CN_HOLIDAYS

def is_holiday(date: Optional[datetime.date] = None) -> bool:
    """
    Check if a given date is a holiday (festival or weekend) in China.

    If holiday data cannot be fetched or loaded from cache, this degrades to
    weekend-only detection (a warning is logged) and retries after a short
    cooldown.
    """
    if date is None:
        date = datetime.datetime.now().date()
        
    # Weekends
    if date.weekday() >= 5:
        return True
        
    holidays = _load_holidays()
    return date.strftime('%Y-%m-%d') in holidays

def is_trading_day(date: Optional[datetime.date] = None) -> bool:
    """
    Check if a given date is a trading day in the Chinese stock market.
    """
    return not is_holiday(date)
