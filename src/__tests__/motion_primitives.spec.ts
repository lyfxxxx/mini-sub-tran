import { afterEach, describe, expect, it, vi } from 'vitest';
import { nextTick } from 'vue';
import { mount } from '@vue/test-utils';
import AccordionPanel from '@/components/AccordionPanel.vue';
import SegmentedControl from '@/components/SegmentedControl.vue';
import NumericTick from '@/components/NumericTick.vue';
import ToastBanner from '@/components/ToastBanner.vue';

afterEach(() => {
  vi.useRealTimers();
});

describe('M-Q4 shared motion primitives', () => {
  describe('AccordionPanel', () => {
    it('mirrors `open` on data-open and keeps slot content mounted by default', async () => {
      const wrapper = mount(AccordionPanel, {
        props: { open: false },
        slots: { default: '<span data-testid="accordion-body">details</span>' },
      });

      const content = wrapper.get('.accordion-content');
      expect(content.attributes('data-open')).toBe('false');
      expect(wrapper.find('.accordion-inner').exists()).toBe(true);
      expect(wrapper.find('[data-testid="accordion-body"]').exists()).toBe(true);

      await wrapper.setProps({ open: true });
      expect(wrapper.get('.accordion-content').attributes('data-open')).toBe('true');
    });

    it('unmounts slot content while closed when unmountWhenClosed is enabled', async () => {
      const wrapper = mount(AccordionPanel, {
        props: { open: false, unmountWhenClosed: true },
        slots: { default: '<span data-testid="accordion-body">details</span>' },
      });

      expect(wrapper.get('.accordion-content').attributes('data-open')).toBe('false');
      expect(wrapper.find('[data-testid="accordion-body"]').exists()).toBe(false);

      await wrapper.setProps({ open: true });
      expect(wrapper.find('[data-testid="accordion-body"]').exists()).toBe(true);

      await wrapper.setProps({ open: false });
      expect(wrapper.find('[data-testid="accordion-body"]').exists()).toBe(false);
    });
  });

  describe('SegmentedControl', () => {
    const options = [
      { id: 'pipeline', label: 'Pipeline', testId: 'tab-pipeline' },
      { id: 'proofread', label: 'Proofread', testId: 'tab-proofread', dotClass: 'bg-accent' },
      { id: 'style', label: 'Style', testId: 'tab-style', disabled: true },
    ];

    it('renders a tablist with tabs, aria-selected, testIds, and the optional status dot', () => {
      const wrapper = mount(SegmentedControl, {
        props: { modelValue: 'pipeline', options, ariaLabel: 'Workspace stages' },
      });

      const tablist = wrapper.get('[role="tablist"]');
      expect(tablist.attributes('aria-label')).toBe('Workspace stages');

      const tabs = wrapper.findAll('[role="tab"]');
      expect(tabs).toHaveLength(3);
      expect(tabs.map((tab) => tab.attributes('data-testid'))).toEqual([
        'tab-pipeline',
        'tab-proofread',
        'tab-style',
      ]);
      expect(tabs.map((tab) => tab.attributes('aria-selected'))).toEqual(['true', 'false', 'false']);
      expect(tabs[2].attributes('disabled')).toBeDefined();

      // Optional dot slot (ModelsEnginesView readiness indicator)
      expect(tabs[0].find('.bg-accent').exists()).toBe(false);
      expect(tabs[1].find('.bg-accent').exists()).toBe(true);
    });

    it('styles the selected tab with bg-surface shadow-tab and never an inline accent fill', () => {
      const wrapper = mount(SegmentedControl, {
        props: { modelValue: 'proofread', options },
      });

      const selected = wrapper.findAll('[role="tab"]')[1];
      const classes = selected.classes();
      expect(classes).toContain('bg-surface');
      expect(classes).toContain('shadow-tab');
      expect(classes).toContain('font-semibold');
      expect(selected.attributes('style') ?? '').not.toContain('--accent');

      const unselected = wrapper.findAll('[role="tab"]')[0];
      expect(unselected.classes()).not.toContain('bg-surface');
      expect(unselected.classes()).toContain('whitespace-nowrap');
    });

    it('emits update:modelValue for enabled tabs only', async () => {
      const wrapper = mount(SegmentedControl, {
        props: { modelValue: 'pipeline', options },
      });

      const tabs = wrapper.findAll('[role="tab"]');
      await tabs[1].trigger('click');
      expect(wrapper.emitted('update:modelValue')).toEqual([['proofread']]);

      await tabs[0].trigger('click');
      expect(wrapper.emitted('update:modelValue')).toEqual([['proofread']]);

      await tabs[2].trigger('click');
      expect(wrapper.emitted('update:modelValue')).toEqual([['proofread']]);
    });
  });

  describe('NumericTick', () => {
    it('keeps exactly one text node and mounts tabular-nums', () => {
      const wrapper = mount(NumericTick, { props: { value: '¥0.01–¥0.02' } });

      const el = wrapper.element as HTMLElement;
      expect(el.classList.contains('tabular-nums')).toBe(true);
      expect(el.childNodes).toHaveLength(1);
      expect(el.childNodes[0].nodeType).toBe(Node.TEXT_NODE);
      expect(el.textContent).toBe('¥0.01–¥0.02');
    });

    it('updates textContent precisely for ranges, counts, and numbers without adding nodes', async () => {
      const wrapper = mount(NumericTick, { props: { value: '$0.01–$0.02' } });
      const el = wrapper.element as HTMLElement;

      expect(el.textContent).toBe('$0.01–$0.02');

      await wrapper.setProps({ value: '$0.02–$0.03' });
      expect(el.textContent).toBe('$0.02–$0.03');
      expect(el.childNodes).toHaveLength(1);

      await wrapper.setProps({ value: 128 });
      expect(el.textContent).toBe('128');

      await wrapper.setProps({ value: '1,204' });
      expect(el.textContent).toBe('1,204');
      expect(el.childNodes).toHaveLength(1);
    });

    it('throttles the bump animation without ever delaying the text itself', async () => {
      vi.useFakeTimers();
      const wrapper = mount(NumericTick, { props: { value: '0', throttleMs: 180 } });
      const el = wrapper.element as HTMLElement;

      for (let i = 1; i <= 5; i += 1) {
        await wrapper.setProps({ value: String(i) });
        await nextTick();
        expect(el.textContent).toBe(String(i));
      }

      // No exception, and the bump class is cleared again after the window.
      vi.advanceTimersByTime(400);
      expect(el.textContent).toBe('5');
      expect(el.classList.contains('numeric-tick-bump')).toBe(false);
    });
  });

  describe('ToastBanner hover/focus pause', () => {
    it('auto-closes after durationMs', () => {
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
      const wrapper = mount(ToastBanner, { props: { message: 'Saved', durationMs: 2500 } });

      vi.advanceTimersByTime(2499);
      expect(wrapper.emitted('close')).toBeUndefined();

      vi.advanceTimersByTime(1);
      expect(wrapper.emitted('close')).toHaveLength(1);
    });

    it('pauses on mouseenter and resumes the remaining time on mouseleave', async () => {
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
      const wrapper = mount(ToastBanner, { props: { message: 'Saved', durationMs: 2500 } });
      const banner = wrapper.get('[role="status"]');

      vi.advanceTimersByTime(1000);
      await banner.trigger('mouseenter');

      // Hovering far beyond the original window must not dismiss.
      vi.advanceTimersByTime(60_000);
      expect(wrapper.emitted('close')).toBeUndefined();

      await banner.trigger('mouseleave');
      vi.advanceTimersByTime(1400);
      expect(wrapper.emitted('close')).toBeUndefined();

      vi.advanceTimersByTime(200);
      expect(wrapper.emitted('close')).toHaveLength(1);
    });

    it('pauses on focusin and resumes on focusout', async () => {
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
      const wrapper = mount(ToastBanner, { props: { message: 'Saved', durationMs: 2500 } });
      const banner = wrapper.get('[role="status"]');

      vi.advanceTimersByTime(500);
      await banner.trigger('focusin');
      vi.advanceTimersByTime(10_000);
      expect(wrapper.emitted('close')).toBeUndefined();

      await banner.trigger('focusout');
      vi.advanceTimersByTime(2000);
      expect(wrapper.emitted('close')).toHaveLength(1);
    });
  });
});
