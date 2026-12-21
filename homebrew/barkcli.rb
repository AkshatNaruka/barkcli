class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.113"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.113/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "10882f04cdc9c27899925d56d418a44677ac6f7e8c76209559d75bbed454a69e"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.113/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "5a8b27f5848ce7128c1f162ffa307cfa6c10ca2f1ed7656756c5e6b6af51c4d9"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.113/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "c7a05c11471f278ff21682251eb0c829e41c071e873cb31a9884a622c4b6807c"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.113/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "0bdc787af9efe896fbcfc7e04cef5fbc6e5133b89d0fd3e957b34d8645ef557b"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end
