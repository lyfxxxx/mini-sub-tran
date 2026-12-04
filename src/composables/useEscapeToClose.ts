import { onBeforeUnmount, watch } from 'vue';

/**
 * Binds a window-level `Escape` handler for as long as the owning modal stays open.
 * The listener is attached lazily on open and removed again on close or unmount, so
 * closed modals never swallow `Escape` presses from other surfaces.
 *
 * @param isOpen reactive getter describing the modal visibility
 * @param onClose invoked when `Escape` is pressed and `canClose()` agrees
 * @param canClose guard used to veto dismissal while a submit is in flight
 */
export function useEscapeToClose(
  isOpen: () => boolean,
  onClose: () => void,
  canClose: () => boolean = () => true,
): void {
  let attached = false;

  const handleKeydown = (event: KeyboardEvent): void => {
    if (event.key !== 'Escape' || event.defaultPrevented || !canClose()) {
      return;
    }
    event.preventDefault();
    onClose();
  };

  const detach = (): void => {
    if (!attached) {
      return;
    }
    window.removeEventListener('keydown', handleKeydown);
    attached = false;
  };

  watch(
    isOpen,
    (open) => {
      if (typeof window === 'undefined') {
        return;
      }
      if (open && !attached) {
        window.addEventListener('keydown', handleKeydown);
        attached = true;
      } else if (!open) {
        detach();
      }
    },
    { immediate: true },
  );

  onBeforeUnmount(detach);
}
