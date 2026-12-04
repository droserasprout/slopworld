namespace SlopWorld
{
    // Natural session-name order: digit runs compare numerically, other characters
    // case-insensitively, with ordinal comparison as the final tie-break.
    internal static class SessionNames
    {
        internal static int Compare(string a, string b)
        {
            int i = 0,
                j = 0;
            while (i < a.Length && j < b.Length)
            {
                if (char.IsDigit(a[i]) && char.IsDigit(b[j]))
                {
                    int si = i,
                        sj = j;
                    while (i < a.Length && char.IsDigit(a[i]))
                        i++;
                    while (j < b.Length && char.IsDigit(b[j]))
                        j++;

                    var na = a.Substring(si, i - si).TrimStart('0');
                    var nb = b.Substring(sj, j - sj).TrimStart('0');
                    if (na.Length != nb.Length)
                        return na.Length - nb.Length;
                    int num = string.CompareOrdinal(na, nb);
                    if (num != 0)
                        return num;
                    continue;
                }

                int c = char.ToLowerInvariant(a[i]).CompareTo(char.ToLowerInvariant(b[j]));
                if (c != 0)
                    return c;
                i++;
                j++;
            }

            if (i < a.Length)
                return 1;
            if (j < b.Length)
                return -1;
            return string.CompareOrdinal(a, b);
        }
    }
}
