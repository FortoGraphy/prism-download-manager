// isim's C++ library has no wide strings; unrar needs them.
#include <string>
template class std::basic_string<wchar_t>;
#include <cwchar>
namespace std {
inline namespace __1 {
wstring to_wstring(unsigned int v) {
  wchar_t text[12];
  int n = 12;
  do text[--n] = L'0' + v % 10;
  while (v /= 10);
  return wstring(text + n, text + 12);
}
}  // namespace __1
}  // namespace std
