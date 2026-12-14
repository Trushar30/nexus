import { MotionConfig } from 'motion/react';
import { lazy, Suspense } from 'react';
import { CommandPalette } from './components/shell/CommandPalette';
import { DevSwitch } from './components/shell/DevSwitch';
import { Toaster } from './components/shell/Toaster';
import { isTauri } from './lib/bridge';
import { ease } from './lib/motion';
import { usePath } from './lib/router';

const Dashboard = lazy(() => import('./views/dashboard/Dashboard'));
const IslandView = lazy(() => import('./views/island/IslandView'));
const PanelView = lazy(() => import('./views/panel/PanelView'));
const NexGallery = lazy(() => import('./views/nex/NexGallery'));
const ToastView = lazy(() => import('./views/toast/ToastView'));

function Route({ path }: { path: string }) {
  if (path.startsWith('/island')) return <IslandView />;
  if (path.startsWith('/panel')) return <PanelView />;
  if (path.startsWith('/toast')) return <ToastView />;
  if (path.startsWith('/nex')) return <NexGallery />;
  return <Dashboard />;
}

export function App() {
  const path = usePath();
  return (
    // reducedMotion="user": transforms and layout animations are skipped when the OS asks.
    <MotionConfig reducedMotion="user" transition={{ duration: 0.28, ease }}>
      <Suspense fallback={null}>
        <Route path={path} />
      </Suspense>
      <CommandPalette />
      {/* The island and toast windows show transfers themselves. */}
      {!path.startsWith('/toast') && <Toaster transfers={!path.startsWith('/island')} />}
      {!isTauri && <DevSwitch path={path} />}
    </MotionConfig>
  );
}
