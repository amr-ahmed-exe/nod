import { SearchPicker } from './search-picker';
import { uiText } from '../lib/chat-language';

const timeZoneLabels = {
  get choose() {
    return uiText('settings.choose_2');
  },
  get search() {
    return uiText('settings.search');
  },
  get placeholder() {
    return uiText('settings.search_2');
  },
  get clear() {
    return uiText('settings.clear_2');
  },
  get list() {
    return uiText('common.time_2');
  },
  get empty() {
    return uiText('settings.no_time');
  },
};

const zones = Intl.supportedValuesOf?.('timeZone') ?? [];

export function TimeZonePicker({
  savedZone,
  ...props
}: {
  value: string;
  savedZone?: string;
  disabled?: boolean;
  labelledBy: string;
  onChange(value: string): void;
}) {
  const choices = [...new Set([savedZone ?? props.value, props.value, 'UTC', ...zones])].sort();
  return (
    <SearchPicker
      {...props}
      options={choices.map((zone) => ({ value: zone, label: zone.replaceAll('_', ' ') }))}
      labels={timeZoneLabels}
    />
  );
}
