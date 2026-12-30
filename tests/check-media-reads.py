"""Require shared backend coverage for media capture across adapters."""
from pathlib import Path
import re

root = Path('server/src/workbench')
sources = [p.read_text() for p in root.rglob('*.rs')]
assert any(re.search(r'\bcapture_read_media\s*\(', s) and 'ToolCompleted' in s
           for s in sources), 'Missing shared tool completion media capture'
for case in ['read_media_survives_source_removal', 'read_media_skips_untrusted_links',
             'read_media_deduplicates_embedded_results']:
    assert any(re.search(r'fn\s+' + case + r'\s*\(', s) for s in sources), case
