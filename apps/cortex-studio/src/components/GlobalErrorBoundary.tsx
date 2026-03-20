import React from "react";

type Props = {
  children: React.ReactNode;
};

type State = {
  hasError: boolean;
  message: string;
};

export default class GlobalErrorBoundary extends React.Component<Props, State> {
  constructor(props: Props) {
    super(props);
    this.state = { hasError: false, message: "" };
  }

  static getDerivedStateFromError(error: Error): State {
    return {
      hasError: true,
      message: error?.message || "Unknown runtime error",
    };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo) {
    // Keep console diagnostics for devtools while rendering a safe fallback UI.
    console.error("[GlobalErrorBoundary] uncaught UI error", error, info);
  }

  private handleRestart = () => {
    window.location.reload();
  };

  render() {
    if (!this.state.hasError) {
      return this.props.children;
    }

    return (
      <div className="min-h-screen w-full bg-surface-1 text-zinc-200 flex items-center justify-center px-6">
        <div className="max-w-xl w-full rounded-xl border border-border bg-surface-2 p-7 shadow-card space-y-4">
          <p className="text-xs uppercase tracking-wider text-zinc-500">Cortex Studio</p>
          <h1 className="text-2xl font-semibold text-zinc-100">Oops! Something went wrong.</h1>
          <p className="text-sm text-zinc-400 leading-relaxed">
            The UI hit an unexpected error. Your data is still safe. Restart the app view to recover.
          </p>
          {this.state.message && (
            <pre className="rounded-lg border border-border bg-surface-3 p-3 text-xs text-zinc-400 overflow-x-auto whitespace-pre-wrap break-words">
              {this.state.message}
            </pre>
          )}
          <div className="pt-1">
            <button
              onClick={this.handleRestart}
              className="px-4 py-2 rounded-md bg-accent text-white text-sm font-medium hover:bg-accent/80 transition-colors"
            >
              Restart
            </button>
          </div>
        </div>
      </div>
    );
  }
}
