export type IslandState = 'idle' | 'notification' | 'reply' | 'file' | 'extending' | 'expanded';

export const ISLAND_STATES: { id: IslandState; label: string }[] = [
  { id: 'idle', label: 'Idle' },
  { id: 'notification', label: 'Notification' },
  { id: 'file', label: 'File transfer' },
  { id: 'extending', label: 'Extending' },
  { id: 'expanded', label: 'Expanded' },
];
