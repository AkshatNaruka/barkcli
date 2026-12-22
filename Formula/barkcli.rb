class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.117"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.117/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "3c7eee98a9ce0e72ae24a4b556304afb3f2943288d92e10f9d5fa0af7f3f29ec"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.117/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "77c0155f1053cde637dfd823e1fac017787794fc0675f5510bbd880c0bcd4546"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.117/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "34da8e6a6cdc58fa2b3410e3a9ea80c07d840adf2580366b464acee1c9af9dac"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.117/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "daa7a1309e102f608c7c59ec9a4cc5c0431e185ae873828911d2d4d4ebe3e385"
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
