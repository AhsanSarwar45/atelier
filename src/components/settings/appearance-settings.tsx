/** Settings > General > Appearance: the theme, and how large the type is. */
'use client';

import { useEffect, useState } from 'react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { ThemeSwitcher } from '@/components/theme-switcher';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Slider } from '@/components/ui/slider';
import { useFieldIds } from '@/hooks/use-field-ids';
import {
  applyFontSize,
  clampFontSize,
  DEFAULT_FONT_SIZE,
  FONT_SIZE_STORAGE_KEY,
  MAX_FONT_SIZE,
  MIN_FONT_SIZE,
} from '@/lib/font-size';
import { DEVICE_PREFERENCES, fontSize as savedSize } from '@/workbench/device-preferences';

export function AppearanceSettings() {
  const fieldId = useFieldIds();
  const [fontSize, setFontSize] = useState(DEFAULT_FONT_SIZE);

  useEffect(() => {
    const read = () => {
      const next = savedSize();
      setFontSize(next);
      applyFontSize(next);
    };
    read();
    window.addEventListener(DEVICE_PREFERENCES, read);
    return () => window.removeEventListener(DEVICE_PREFERENCES, read);
  }, []);

  const change = (value: number) => {
    const next = clampFontSize(value);
    setFontSize(next);
    applyFontSize(next);
    localStorage.setItem(FONT_SIZE_STORAGE_KEY, String(next));
  };

  return (
      <SettingsGroup title="Appearance">
        <SettingRow label="Theme" stack data-testid="appearance-theme">
          <ThemeSwitcher />
        </SettingRow>
        <SettingRow
          data-testid="appearance-type"
          label="Font size"
          htmlFor={fieldId('font-size')}
          description={`${MIN_FONT_SIZE}–${MAX_FONT_SIZE} px`}
          stack
        >
          <Slider
            id={fieldId('font-size')}
            min={MIN_FONT_SIZE}
            max={MAX_FONT_SIZE}
            value={fontSize}
            onChange={(e) => change(Number(e.target.value))}
            className="min-w-0 flex-1"
          />
          <Input
            type="number"
            min={MIN_FONT_SIZE}
            max={MAX_FONT_SIZE}
            value={fontSize}
            onChange={(e) => change(Number(e.target.value))}
            containerClassName="w-20"
            className="tabular-nums"
            aria-label="Font size in pixels"
          />
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              change(DEFAULT_FONT_SIZE);
              localStorage.removeItem(FONT_SIZE_STORAGE_KEY);
            }}
          >
            Reset
          </Button>
        </SettingRow>
      </SettingsGroup>
  );
}
