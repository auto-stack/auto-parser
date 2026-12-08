// Mini TypeScript counter controller
interface WidgetConfig {
  label: string;
  initial: number;
}

class CounterWidget {
  mount(root: string): void {
    const start: number = 1;
    console.log(root, start);
  }

  increment(val: number): number {
    if (val < 10) {
      return val + 1;
    } else {
      return 10;
    }
  }
}

function initWidget(name: string): number {
  const widget = newWidget(name);
  return widget;
}
