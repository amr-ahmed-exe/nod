import { SearchPicker } from './search-picker';
import { uiText } from '../lib/chat-language';

const timeZoneLabels = {
  get choose() {
    return uiText('settings.choose_time_zone');
  },
  get search() {
    return uiText('settings.search_time_zones');
  },
  get placeholder() {
    return uiText('settings.search_city_or_time_zone');
  },
  get clear() {
    return uiText('settings.clear_time_zone_search');
  },
  get list() {
    return uiText('common.time_zones');
  },
  get empty() {
    return uiText('settings.no_time_zones_found');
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
